//! Pictures dropped on the window on a Mac that are not files yet, which
//! winit (0.30) does not take: it asks for files alone. A browser's picture
//! and the thumbnail of a screenshot just taken are promises: the program
//! dragged from writes the file once it is told where. Others give the
//! picture itself.
//!
//! A view over the window's own takes them. It draws nothing and lets
//! clicks through; files that are there already still go to winit. What was
//! dropped comes back through a channel (`Application::drain_drops`).

use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::sync::mpsc::Sender;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
use objc2::{ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSDragOperation, NSDraggingDestination, NSDraggingInfo,
    NSFilePromiseReceiver, NSPasteboard, NSPasteboardTypePNG, NSPasteboardTypeTIFF,
    NSPasteboardURLReadingFileURLsOnlyKey, NSView,
};
use objc2_foundation::{
    NSArray, NSDictionary, NSError, NSNumber, NSOperationQueue, NSPoint, NSString, NSURL,
};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

use super::Wakeup;

/// A file dropped, or why there is none, with the drag's window position.
/// Promised files can arrive long after the drop, so the position cannot be
/// sampled again when the event loop drains the channel.
pub(crate) struct Dropped {
    pub(crate) result: Result<PathBuf, String>,
    /// Window-base coordinates from `performDragOperation:`'s
    /// `draggingLocation`.
    pub(crate) position: (f64, f64),
}

/// What a link dragged from a browser is promised as: not a file anyone
/// wants the path of.
const LINK: &str = "com.apple.web-internet-location";

pub(crate) struct DropState {
    dropped: Sender<Dropped>,
    wakeup: Wakeup,
    /// Where promised files are waited for.
    queue: Retained<NSOperationQueue>,
}

define_class!(
    // SAFETY: NSView asks nothing of its subclasses, and this has no `Drop`.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "LightedDropView"]
    #[ivars = DropState]
    struct DropView;

    unsafe impl NSObjectProtocol for DropView {}

    impl DropView {
        /// Nowhere: clicks go to winit's view below.
        #[unsafe(method(hitTest:))]
        fn hit_test(&self, _point: NSPoint) -> *mut NSView {
            std::ptr::null_mut()
        }
    }

    unsafe impl NSDraggingDestination for DropView {
        #[unsafe(method(draggingEntered:))]
        fn dragging_entered(&self, drag: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            operation(drag)
        }

        #[unsafe(method(draggingUpdated:))]
        fn dragging_updated(&self, drag: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            operation(drag)
        }

        #[unsafe(method(prepareForDragOperation:))]
        fn prepare(&self, _drag: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
            true
        }

        #[unsafe(method(performDragOperation:))]
        fn perform(&self, drag: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
            let at = drag.draggingLocation();
            self.take(&drag.draggingPasteboard(), (at.x, at.y))
        }
    }
);

impl DropView {
    /// Take what was let go. False if it is nothing for lighted.
    fn take(&self, pasteboard: &NSPasteboard, position: (f64, f64)) -> bool {
        let state = self.ivars();
        let answer = match offered(pasteboard) {
            None => return false,
            Some(Offered::Files(files)) => files.into_iter().map(Ok).collect(),
            Some(Offered::Promises(promises)) => match new_folder() {
                Ok(folder) => {
                    for promise in &promises {
                        receive(promise, &folder, state, position);
                    }
                    return true;
                }
                Err(err) => vec![Err(err)],
            },
            Some(Offered::Picture) => vec![save_picture(pasteboard)],
        };
        for result in answer {
            let _ = state.dropped.send(Dropped { result, position });
        }
        let _ = state.wakeup.send_event(());
        true
    }
}

/// Take pictures dropped on `window`: each goes to `dropped`, and the event
/// loop is woken.
pub(crate) fn listen(window: &Window, dropped: Sender<Dropped>, wakeup: Wakeup) {
    let Some(main_thread) = MainThreadMarker::new() else {
        return;
    };
    let Ok(RawWindowHandle::AppKit(handle)) = window.window_handle().map(|h| h.as_raw()) else {
        return;
    };
    // SAFETY: winit's view, which lives as long as `window`.
    let below: &NSView = unsafe { handle.ns_view.cast().as_ref() };
    let state = DropState {
        dropped,
        wakeup,
        queue: NSOperationQueue::new(),
    };
    let view = DropView::alloc(main_thread).set_ivars(state);
    // SAFETY: NSView's initializer, with its signature.
    let view: Retained<DropView> = unsafe { msg_send![super(view), initWithFrame: below.bounds()] };
    view.setAutoresizingMask(
        NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
    );
    let mut types = NSFilePromiseReceiver::readableDraggedTypes().to_vec();
    types.extend(picture_types().iter().map(|&kind| kind.into()));
    view.registerForDraggedTypes(&NSArray::from_retained_slice(&types));
    // (Which keeps it.)
    below.addSubview(&view);
}

/// The kinds of picture taken, the better first.
fn picture_types() -> [&'static NSString; 2] {
    // SAFETY: constants of AppKit.
    unsafe { [NSPasteboardTypePNG, NSPasteboardTypeTIFF] }
}

/// What the pointer shows, and the program dragged from is told: a copy,
/// if it allows that.
fn operation(drag: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
    if offered(&drag.draggingPasteboard()).is_none() {
        return NSDragOperation::None;
    }
    let allowed = drag.draggingSourceOperationMask();
    if allowed.contains(NSDragOperation::Copy) {
        NSDragOperation::Copy
    } else {
        allowed & NSDragOperation::Generic
    }
}

/// What a drag holds for lighted.
enum Offered {
    /// Files that are there.
    Files(Vec<PathBuf>),
    /// Files to be written by the program dragged from.
    Promises(Vec<Retained<NSFilePromiseReceiver>>),
    /// A picture's data.
    Picture,
}

/// The files copied in the Finder. (Not asked of arboard, which takes the
/// path of a web link for a file's: see `files_on`.)
#[cfg(not(test))]
pub(crate) fn copied_files() -> Vec<PathBuf> {
    files_on(&NSPasteboard::generalPasteboard())
}

/// The files `pasteboard` names.
fn files_on(pasteboard: &NSPasteboard) -> Vec<PathBuf> {
    // SAFETY: the key is a constant, its value a number, as it must be.
    let urls = unsafe {
        let files_only = NSDictionary::<NSString, AnyObject>::from_slices(
            &[NSPasteboardURLReadingFileURLsOnlyKey],
            &[NSNumber::new_bool(true).as_ref()],
        );
        pasteboard.readObjectsForClasses_options(
            &NSArray::from_slice(&[NSURL::class()]),
            Some(&files_only),
        )
    };
    urls.iter()
        .flat_map(|urls| urls.iter())
        .filter_map(|url| url.downcast::<NSURL>().ok())
        // (Asked for files only, macOS 15 gives web links all the same; and
        // `https://example.com/a.png` has a path too, `/a.png`.)
        .filter(|url| url.isFileURL())
        .filter_map(|url| url.to_file_path())
        .collect()
}

/// The best of what `pasteboard` has: a file as it is, with its name,
/// rather than a picture made anew.
fn offered(pasteboard: &NSPasteboard) -> Option<Offered> {
    let files = files_on(pasteboard);
    if !files.is_empty() {
        return Some(Offered::Files(files));
    }
    // SAFETY: a class that reads pasteboards, and no options.
    let promises = unsafe {
        pasteboard.readObjectsForClasses_options(
            &NSArray::from_slice(&[NSFilePromiseReceiver::class()]),
            None,
        )
    };
    let promises: Vec<_> = promises
        .iter()
        .flat_map(|promises| promises.iter())
        .filter_map(|promise| promise.downcast::<NSFilePromiseReceiver>().ok())
        .filter(|promise| !promise.fileTypes().iter().any(|t| t.to_string() == LINK))
        .collect();
    if !promises.is_empty() {
        return Some(Offered::Promises(promises));
    }
    pasteboard
        .availableTypeFromArray(&NSArray::from_slice(&picture_types()))
        .map(|_| Offered::Picture)
}

/// Have a promised file written to `folder`; it is handed on once it is
/// there, which for a large one takes a while.
fn receive(
    promise: &NSFilePromiseReceiver,
    folder: &Path,
    state: &DropState,
    position: (f64, f64),
) {
    let (dropped, wakeup) = (state.dropped.clone(), state.wakeup.clone());
    let reader = block2::RcBlock::new(move |url: NonNull<NSURL>, err: *mut NSError| {
        // SAFETY: AppKit's, for as long as this runs; no error is null.
        let file = match unsafe { err.as_ref() } {
            Some(err) => Err(err.localizedDescription().to_string()),
            None => unsafe { url.as_ref() }
                .to_file_path()
                .ok_or_else(|| "it has no path".to_string()),
        };
        let _ = dropped.send(Dropped {
            result: file,
            position,
        });
        let _ = wakeup.send_event(());
    });
    let Some(folder) = NSURL::from_directory_path(folder) else {
        return;
    };
    // SAFETY: no options; the block may run on the queue's threads, as what
    // it holds is `Send` and `Sync`.
    unsafe {
        promise.receivePromisedFilesAtDestination_options_operationQueue_reader(
            &folder,
            &NSDictionary::new(),
            &state.queue,
            &reader,
        );
    }
}

/// A folder for the files of one drop, which keep their names.
fn new_folder() -> Result<PathBuf, String> {
    let folder = super::terminal::new_picture_path("dropped")?;
    std::fs::create_dir(&folder).map_err(|err| format!("{}: {err}", folder.display()))?;
    Ok(folder)
}

/// The picture `pasteboard` holds, as a PNG file.
fn save_picture(pasteboard: &NSPasteboard) -> Result<PathBuf, String> {
    let data = picture_types()
        .iter()
        .find_map(|kind| pasteboard.dataForType(kind))
        .ok_or("the picture is gone")?;
    let picture = image::load_from_memory(&data.to_vec()).map_err(|err| err.to_string())?;
    let path = super::terminal::new_picture_path("dropped")?.with_extension("png");
    picture
        .to_rgba8()
        .save_with_format(&path, image::ImageFormat::Png)
        .map_err(|err| format!("{}: {err}", path.display()))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_foundation::NSData;

    /// A pasteboard of the test's own: the user's clipboard is not touched.
    struct Board(Retained<NSPasteboard>);

    impl Board {
        fn with(contents: &[(&NSString, &[u8])]) -> Self {
            let board = NSPasteboard::pasteboardWithUniqueName();
            let kinds: Vec<&NSString> = contents.iter().map(|(kind, _)| *kind).collect();
            // SAFETY: no owner: the data is given right away.
            unsafe { board.declareTypes_owner(&NSArray::from_slice(&kinds), None) };
            for (kind, data) in contents {
                assert!(board.setData_forType(Some(&NSData::with_bytes(data)), kind));
            }
            Self(board)
        }
    }

    impl Drop for Board {
        fn drop(&mut self) {
            // SAFETY: the pasteboard is the test's own, and not used again.
            let _: () = unsafe { msg_send![&self.0, releaseGlobally] };
        }
    }

    fn picture(format: image::ImageFormat) -> Vec<u8> {
        let pixels = image::RgbaImage::from_raw(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 255]);
        let mut data = std::io::Cursor::new(Vec::new());
        pixels.unwrap().write_to(&mut data, format).unwrap();
        data.into_inner()
    }

    #[test]
    fn a_dropped_picture_becomes_a_png_file() {
        let [png, tiff] = picture_types();
        for (kind, format) in [
            (png, image::ImageFormat::Png),
            (tiff, image::ImageFormat::Tiff),
        ] {
            let board = Board::with(&[(kind, &picture(format))]);
            assert!(matches!(offered(&board.0), Some(Offered::Picture)));
            let path = save_picture(&board.0).unwrap();
            let read = image::open(&path).unwrap().to_rgba8();
            let _ = std::fs::remove_file(&path);
            assert_eq!(read.as_raw(), &[255, 0, 0, 255, 0, 0, 255, 255]);
        }
        let broken = Board::with(&[(png, b"no picture")]);
        assert!(save_picture(&broken.0).is_err());
    }

    #[test]
    fn a_file_is_taken_rather_than_its_picture() {
        let [png, _] = picture_types();
        let url = NSString::from_str("public.file-url");
        let board = Board::with(&[
            (png, &picture(image::ImageFormat::Png)),
            (&url, b"file:///tmp/a%20b.png"),
        ]);
        let Some(Offered::Files(files)) = offered(&board.0) else {
            panic!("not the file");
        };
        assert_eq!(files, [PathBuf::from("/tmp/a b.png")]);
    }

    #[test]
    fn text_and_links_are_not_taken() {
        let text = NSString::from_str("public.utf8-plain-text");
        let link = NSString::from_str("public.url");
        let board = Board::with(&[(&text, b"hello"), (&link, b"https://example.com/a.png")]);
        assert_eq!(files_on(&board.0), [] as [PathBuf; 0]);
        assert!(offered(&board.0).is_none());
    }
}
