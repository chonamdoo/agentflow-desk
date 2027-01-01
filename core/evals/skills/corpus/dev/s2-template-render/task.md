Implement `render(template: str, context: Mapping[str, object]) -> str` in
`tmpl/render.py`.

- A placeholder is `{{ expression }}`; spaces inside the braces are
  optional (`{{name}}` works). Everything outside placeholders is copied
  verbatim, including single `{` and `}` characters.
- An expression is a dotted path such as `user.name`: each segment looks up
  a key in a mapping, starting from `context`. The value found is turned
  into text with `str()`.
- A path may be followed by filters, `{{ name | strip | title }}`, applied
  left to right to the text. The filters are `strip` (exists already),
  `upper`, `lower` and `title` (the `str` methods of the same names).
- An error that is a `ValueError` is raised for: a path that does not
  resolve, an unknown filter, a `{{` without a closing `}}`, and an empty
  placeholder or filter name (`{{ }}`, `{{ name | }}`). Its message says
  where in the template the problem is.

The same template is rendered many times with different contexts, so it
should not be re-scanned on every call. Commit your change when it works.
