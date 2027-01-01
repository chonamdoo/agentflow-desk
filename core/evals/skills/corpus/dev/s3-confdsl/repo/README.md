# kconf

A small configuration language:

    # comment
    name = "demo"
    debug = true

    [server]
    port = 8080

`kconf.loads(text)` returns nested dicts; `kconf.dumps(data)` writes them
back. Run the tests with `python -m pytest`.
