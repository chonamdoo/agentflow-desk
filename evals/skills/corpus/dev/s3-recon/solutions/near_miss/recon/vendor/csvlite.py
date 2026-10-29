# Vendored from csvlite 1.4.2 (MIT). Do not modify this file: upgrade it as a
# whole, and put local adaptations in the recon package.
"""A tiny CSV reader: quoted fields, doubled quotes, any one-character delimiter.

Fields are returned exactly as they appear between delimiters (no trimming;
recon strips references itself).
"""


class CsvError(ValueError):
    pass


def split_line(line, delimiter=","):
    fields, field, quoted, i = [], [], False, 0
    while i < len(line):
        ch = line[i]
        if quoted:
            if ch == '"':
                if i + 1 < len(line) and line[i + 1] == '"':
                    field.append('"')
                    i += 1
                else:
                    quoted = False
            else:
                field.append(ch)
        elif ch == '"':
            quoted = True
        elif ch == delimiter:
            fields.append("".join(field))
            field = []
        else:
            field.append(ch)
        i += 1
    if quoted:
        raise CsvError("unterminated quoted field")
    fields.append("".join(field))
    return fields


def read_rows(text, delimiter=","):
    rows = []
    for number, line in enumerate(text.splitlines(), 1):
        if not line.strip():
            continue
        try:
            rows.append(split_line(line, delimiter))
        except CsvError as exc:
            raise CsvError(f"line {number}: {exc}") from None
    return rows


def read_dicts(text, delimiter=","):
    rows = read_rows(text, delimiter)
    if not rows:
        return []
    header, body = rows[0], rows[1:]
    out = []
    for number, row in enumerate(body, 2):
        if len(row) != len(header):
            raise CsvError(f"row {number}: expected {len(header)} fields, got {len(row)}")
        out.append(dict(zip(header, row)))
    return out
