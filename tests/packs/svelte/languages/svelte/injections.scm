; The captures and settings as Zed's queries name them.
(script_element
  (start_tag
    (attribute
      (attribute_name) @_name
      (#eq? @_name "lang")
      (quoted_attribute_value (attribute_value) @language)))
  (raw_text) @content)

(script_element
  (start_tag (attribute (attribute_name) @_name)*)
  (raw_text) @content
  (#not-any-of? @_name "lang")
  (#set! language "javascript"))

(style_element
  (raw_text) @content
  (#set! language "css"))
