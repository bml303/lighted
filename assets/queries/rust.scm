; lighted's bundled Rust highlighting query.
;
; Capture names follow Zed's conventions (@comment, @string, @keyword, ...),
; which is what lets Zed theme files (their `syntax` scope table) apply
; directly — see the plugin-strategy section of the README.
;
; If a Zed *rust* extension with its own `languages/rust/highlights.scm` is
; installed, lighted prefers that file; this bundled query is the fallback
; (and the reference for what a minimal query looks like).

; --- comments -------------------------------------------------------------

(line_comment) @comment
(block_comment) @comment
(doc_comment) @comment

; --- strings and chars ----------------------------------------------------

(string_literal) @string
(raw_string_literal) @string
(char_literal) @string
(escape_sequence) @string.special

; --- literals -------------------------------------------------------------

(boolean_literal) @constant.builtin
(integer_literal) @number
(float_literal) @number
(negative_literal) @number

; --- keywords -------------------------------------------------------------
; Anonymous tokens are matched by their literal text.

[
  "as" "async" "await" "break" "const" "continue" "dyn" "else" "enum"
  "extern" "fn" "for" "gen" "if" "impl" "in" "let" "loop" "match" "mod"
  "move" "pub" "ref" "return" "static" "struct" "trait" "type" "union"
  "unsafe" "use" "where" "while" "yield"
] @keyword

; Path-ish keywords are named nodes in this grammar.
(self) @constant.builtin
(crate) @keyword
(super) @keyword

; --- types ----------------------------------------------------------------

(type_identifier) @type
(primitive_type) @type
(scoped_type_identifier) @type

; --- functions, methods, fields -------------------------------------------

(function_item name: (identifier) @function)
(call_expression function: (identifier) @function)
(field_expression field: (field_identifier) @property)
(macro_invocation macro: (identifier) @function)
(macro_definition name: (identifier) @function)

; --- attributes and macro internals ---------------------------------------

(attribute_item) @attribute
(metavariable) @property
(lifetime) @property

; --- punctuation (subtle gray, keeps code readable) ------------------------

[
  "(" ")" "[" "]" "{" "}"
  ";" "," "."
] @punctuation.bracket