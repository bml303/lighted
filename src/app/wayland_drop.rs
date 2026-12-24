//! Files dropped on the window under Wayland, which winit (0.30) does not
//! report: it has `DroppedFile` from X11, Windows and the Mac only.
//!
//! A thread listens on winit's own connection to the compositor, with an
//! event queue of its own: a drag is announced only to the client whose
//! window it is over, so a second connection would never hear of it. What
//! was dropped comes back through a channel (`Application::drain_drops`).

use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::io::{self, Read};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, RawFd};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use wayland_client::backend::{Backend, ObjectData, WaylandError};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_data_device::{self, WlDataDevice};
use wayland_client::protocol::wl_data_device_manager::{DndAction, WlDataDeviceManager};
use wayland_client::protocol::wl_data_offer::{self, WlDataOffer};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop};
use winit::raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
use winit::window::Window;

use super::Wakeup;

/// How a list of files is offered.
const URI_LIST: &str = "text/uri-list";
/// How long the program dragged from may take to say which files.
const PATIENCE: Duration = Duration::from_secs(5);
/// And how much it may say.
const MOST: usize = 4 * 1024 * 1024;

/// A file dropped on the window, with the pointer's place in it.
pub(crate) struct Dropped {
    pub(crate) path: PathBuf,
    /// Surface-local logical pixels, as the Wayland drag events report them.
    pub(crate) position: (f64, f64),
}

/// The thread listening for drops. It ends when this is dropped.
pub(crate) struct DropListener {
    /// Closed to end the thread.
    stop: Option<UnixStream>,
    thread: Option<std::thread::JoinHandle<()>>,
    /// Keeps winit's connection open for as long as the thread uses it.
    _window: Arc<Window>,
}

impl DropListener {
    /// Listen for files dropped on `window`; `None` when it is not a
    /// Wayland window (then winit reports them).
    pub(crate) fn start(
        window: Arc<Window>,
        dropped: Sender<Dropped>,
        wakeup: Wakeup,
    ) -> Option<Self> {
        let RawDisplayHandle::Wayland(display) = window.display_handle().ok()?.as_raw() else {
            return None;
        };
        // SAFETY: the display is winit's, open for as long as the window is,
        // and `DropListener` holds the window until the thread, which has the
        // only other use of this backend, has ended (see `drop`).
        let backend = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
        let connection = Connection::from_backend(backend);
        let (stop, stopped) = UnixStream::pair().ok()?;
        let thread = std::thread::Builder::new()
            .name("wayland-drop".to_string())
            .spawn(move || {
                if let Err(err) = listen(&connection, &stopped, dropped, wakeup) {
                    eprintln!("lighted: files cannot be dropped on the window: {err}");
                }
            })
            .ok()?;
        Some(Self {
            stop: Some(stop),
            thread: Some(thread),
            _window: window,
        })
    }
}

impl Drop for DropListener {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The thread: hand on what is dropped until `stopped` is closed.
fn listen(
    connection: &Connection,
    stopped: &UnixStream,
    dropped: Sender<Dropped>,
    wakeup: Wakeup,
) -> Result<(), Box<dyn std::error::Error>> {
    let (globals, mut queue) = registry_queue_init::<Drops>(connection)?;
    let handle = queue.handle();
    let mut drops = Drops {
        manager: globals.bind(&handle, 1..=3, ())?,
        seats: Vec::new(),
        drag: HashMap::new(),
        released: VecDeque::new(),
    };
    for global in globals.contents().clone_list() {
        if global.interface == WlSeat::interface().name {
            drops.add_seat(globals.registry(), global.name, &handle);
        }
    }
    while wait(connection, &mut queue, &mut drops, stopped)? {
        while let Some(drag) = drops.released.pop_front() {
            let position = drag.position;
            match drag.files(connection, stopped) {
                Ok(files) => {
                    for path in files {
                        let _ = dropped.send(Dropped { path, position });
                    }
                    let _ = wakeup.send_event(());
                }
                Err(err) => eprintln!("lighted: the dropped files could not be read: {err}"),
            }
        }
    }
    Ok(())
}

/// Wait for events and take them. False once `stopped` is closed.
fn wait(
    connection: &Connection,
    queue: &mut EventQueue<Drops>,
    drops: &mut Drops,
    stopped: &UnixStream,
) -> Result<bool, Box<dyn std::error::Error>> {
    if queue.dispatch_pending(drops)? > 0 {
        return Ok(true);
    }
    connection.flush()?;
    // (None: events came in the meantime, read by winit's thread.)
    let Some(guard) = queue.prepare_read() else {
        return Ok(true);
    };
    let ready = poll(
        [guard.connection_fd().as_raw_fd(), stopped.as_raw_fd()],
        None,
    )?;
    if ready[1] {
        return Ok(false);
    }
    if ready[0] {
        match guard.read() {
            Ok(_) => {}
            // (winit's thread was first to read.)
            Err(WaylandError::Io(err)) if err.kind() == io::ErrorKind::WouldBlock => {}
            Err(err) => return Err(err.into()),
        }
    }
    Ok(true)
}

/// Wait until one of `fds` can be read (or is closed): which can. None
/// after `patience`.
fn poll(fds: [RawFd; 2], patience: Option<Duration>) -> io::Result<[bool; 2]> {
    let mut polled = fds.map(|fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    });
    let millis = patience.map_or(-1, |p| p.as_millis() as libc::c_int);
    // SAFETY: the pointer and the length are those of `polled`.
    if unsafe { libc::poll(polled.as_mut_ptr(), 2, millis) } < 0 {
        let err = io::Error::last_os_error();
        if err.kind() != io::ErrorKind::Interrupted {
            return Err(err);
        }
        return Ok([false; 2]);
    }
    Ok(polled.map(|p| p.revents != 0))
}

/// Something dragged over the window.
struct Drag {
    offer: WlDataOffer,
    /// It is files, which is told to the program dragged from.
    files: bool,
    /// Where the pointer is in the window, in surface-local logical pixels.
    position: (f64, f64),
}

impl Drag {
    /// The files let go over the window, asked of the program they come
    /// from.
    fn files(self, connection: &Connection, stopped: &UnixStream) -> io::Result<Vec<PathBuf>> {
        let (mut from, to) = io::pipe()?;
        self.offer.receive(URI_LIST.to_string(), to.as_fd());
        connection.flush().map_err(io::Error::other)?;
        // (Ours closed, the pipe ends when the other program closes its.)
        drop(to);
        let list = read_list(&mut from, stopped.as_fd())?;
        // Done with: it was copied. (To say so of a drag that has no action
        // is an error, which would end the connection, and lighted.)
        let action = self.offer.data::<Offer>().is_some_and(Offer::has_action);
        if action && self.offer.version() >= wl_data_offer::REQ_FINISH_SINCE {
            self.offer.finish();
        }
        Ok(files_in(&list))
    }
}

impl Drop for Drag {
    fn drop(&mut self) {
        self.offer.destroy();
    }
}

/// All that comes through `from`, for as long as `PATIENCE` lasts and
/// `stopped` is open.
fn read_list(from: &mut (impl Read + AsRawFd), stopped: BorrowedFd) -> io::Result<Vec<u8>> {
    let until = Instant::now() + PATIENCE;
    let mut list = Vec::new();
    let mut part = [0; 4096];
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let ready = poll([from.as_raw_fd(), stopped.as_raw_fd()], Some(left))?;
        if ready[1] {
            return Err(io::ErrorKind::Interrupted.into());
        }
        if !ready[0] {
            continue;
        }
        match from.read(&mut part)? {
            0 => return Ok(list),
            n => list.extend_from_slice(&part[..n]),
        }
        if list.len() > MOST {
            return Err(io::Error::other("the list is too long"));
        }
    }
}

/// The files of a `text/uri-list`: a URI a line. Others than `file:` (a
/// link dragged from a browser) are not files.
fn files_in(list: &[u8]) -> Vec<PathBuf> {
    list.split(|&b| b == b'\n' || b == b'\r')
        .filter_map(|line| {
            let rest = line.strip_prefix(b"file://")?;
            // (What is before the path is the computer's name, if any.)
            let path = &rest[rest.iter().position(|&b| b == b'/')?..];
            Some(PathBuf::from(OsString::from_vec(percent_decoded(path))))
        })
        .collect()
}

/// `text` with its `%41` as the bytes they stand for.
fn percent_decoded(text: &[u8]) -> Vec<u8> {
    let digit = |at: usize| text.get(at).and_then(|&b| char::from(b).to_digit(16));
    let mut decoded = Vec::with_capacity(text.len());
    let mut at = 0;
    while at < text.len() {
        if text[at] == b'%'
            && let (Some(high), Some(low)) = (digit(at + 1), digit(at + 2))
        {
            decoded.push((high * 16 + low) as u8);
            at += 3;
        } else {
            decoded.push(text[at]);
            at += 1;
        }
    }
    decoded
}

/// What is known of an offer, as its events tell it.
#[derive(Default)]
struct Offer(std::sync::Mutex<OfferState>);

#[derive(Default)]
struct OfferState {
    files: bool,
    action: bool,
}

impl Offer {
    fn state(&self) -> std::sync::MutexGuard<'_, OfferState> {
        self.0.lock().unwrap_or_else(|err| err.into_inner())
    }

    fn has_files(&self) -> bool {
        self.state().files
    }

    fn has_action(&self) -> bool {
        self.state().action
    }
}

/// The thread's state.
struct Drops {
    manager: WlDataDeviceManager,
    /// Each seat (a pointer and a keyboard), by its global's name.
    seats: Vec<(u32, WlSeat, WlDataDevice)>,
    /// What is over the window, for each seat's data device.
    drag: HashMap<usize, Drag>,
    /// What was let go there, to be read, in release order.
    released: VecDeque<Drag>,
}

impl Drops {
    fn add_seat(&mut self, registry: &WlRegistry, name: u32, handle: &QueueHandle<Self>) {
        let seat: WlSeat = registry.bind(name, 1, handle, ());
        let device = self.manager.get_data_device(&seat, handle, ());
        self.seats.push((name, seat, device));
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Drops {
    fn event(
        drops: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        handle: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global {
                name, interface, ..
            } if interface == WlSeat::interface().name => drops.add_seat(registry, name, handle),
            wl_registry::Event::GlobalRemove { name } => {
                drops.seats.retain(|(seat, _, device)| {
                    if *seat == name && device.version() >= wl_data_device::REQ_RELEASE_SINCE {
                        device.release();
                    }
                    *seat != name
                });
            }
            _ => {}
        }
    }
}

impl Dispatch<WlDataDevice, ()> for Drops {
    fn event(
        drops: &mut Self,
        device: &WlDataDevice,
        event: wl_data_device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // A seat has its own data device; their drags must not overwrite
        // one another. The object id is stable for the device's lifetime.
        let seat = device.id().as_ptr() as usize;
        match event {
            wl_data_device::Event::Enter {
                serial, x, y, id, ..
            } => {
                if let Some(offer) = id {
                    let files = offer.data::<Offer>().is_some_and(Offer::has_files);
                    // The pointer shows whether it can be let go here.
                    offer.accept(serial, files.then(|| URI_LIST.to_string()));
                    if offer.version() >= wl_data_offer::REQ_SET_ACTIONS_SINCE {
                        let action = if files {
                            DndAction::Copy
                        } else {
                            DndAction::None
                        };
                        offer.set_actions(action, action);
                    }
                    drops.drag.insert(
                        seat,
                        Drag {
                            offer,
                            files,
                            position: (x, y),
                        },
                    );
                } else {
                    drops.drag.remove(&seat);
                }
            }
            wl_data_device::Event::Motion { x, y, .. } => {
                if let Some(drag) = drops.drag.get_mut(&seat) {
                    drag.position = (x, y);
                }
            }
            wl_data_device::Event::Leave => {
                drops.drag.remove(&seat);
            }
            wl_data_device::Event::Drop => {
                if let Some(drag) = drops.drag.remove(&seat).filter(|drag| drag.files) {
                    drops.released.push_back(drag);
                }
            }
            // The clipboard's, which is arboard's to read.
            wl_data_device::Event::Selection { id: Some(offer) } => offer.destroy(),
            _ => {}
        }
    }

    fn event_created_child(opcode: u16, handle: &QueueHandle<Self>) -> Arc<dyn ObjectData> {
        // (Offers are all a data device makes.)
        debug_assert_eq!(opcode, wl_data_device::EVT_DATA_OFFER_OPCODE);
        handle.make_data::<WlDataOffer, _>(Offer::default())
    }
}

impl Dispatch<WlDataOffer, Offer> for Drops {
    fn event(
        _: &mut Self,
        _: &WlDataOffer,
        event: wl_data_offer::Event,
        offer: &Offer,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_offer::Event::Offer { mime_type } if mime_type == URI_LIST => {
                offer.state().files = true;
            }
            wl_data_offer::Event::Action { dnd_action } => {
                offer.state().action =
                    matches!(dnd_action, WEnum::Value(action) if !action.is_empty());
            }
            _ => {}
        }
    }
}

delegate_noop!(Drops: ignore WlSeat);
delegate_noop!(Drops: WlDataDeviceManager);

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn the_files_of_a_list_of_uris() {
        let list = b"# from a file manager\r\nfile:///home/a/My%20file%281%29.png\r\n\
            https://example.com/x.png\r\nfile://localhost/tmp/%C3%A4.txt\r\nfile:///100%\r\n";
        let files: Vec<PathBuf> = ["/home/a/My file(1).png", "/tmp/ä.txt", "/100%"]
            .map(PathBuf::from)
            .into();
        assert_eq!(files_in(list), files);
        assert!(files_in(b"").is_empty());
        // A name that is not UTF-8 is still that file's.
        let odd = files_in(b"file:///%FF");
        assert_eq!(odd, [PathBuf::from(OsString::from_vec(vec![b'/', 0xff]))]);
    }

    #[test]
    fn a_list_is_read_to_its_end_or_until_lighted_ends() {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let (mut from, mut to) = io::pipe().unwrap();
        to.write_all(b"file:///a").unwrap();
        drop(to);
        assert_eq!(read_list(&mut from, ours.as_fd()).unwrap(), b"file:///a");
        // (`_to` open: nothing would end the reading.)
        let (mut from, _to) = io::pipe().unwrap();
        drop(theirs);
        assert!(read_list(&mut from, ours.as_fd()).is_err());
    }
}
