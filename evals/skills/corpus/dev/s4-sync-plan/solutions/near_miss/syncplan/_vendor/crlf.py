"""CRLF helper."""


def strip_cr(line: str) -> str:
    return line.removesuffix("\r")
