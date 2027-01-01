# syncplan

Plans a one-way sync from a source tree to a destination tree, given a
listing of each (produced by `lister` on the machine that holds the tree).
It prints what to create, move, copy, update and delete; it never touches
files itself.

```
python -m syncplan.cli examples/local.lst examples/nas.lst --delete
```

A listing line is `<size> <mtime> <sha1> <path>`; `#` starts a comment.
Run the tests with `python -m pytest`.
