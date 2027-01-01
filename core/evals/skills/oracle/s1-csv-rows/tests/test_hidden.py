"""Hidden behavioural tests of s1-csv-rows."""

import pytest

from rowcheck.validate import validate_file


def _write(tmp_path, text):
    path = tmp_path / "rows.csv"
    path.write_bytes(text.encode("utf-8"))
    return path


def test_reports_bad_rows_with_the_first_failing_column(tmp_path, capsys):
    path = _write(tmp_path, (
        "id,email,age,note\r\n"
        "1,a@b.c,30,ok\r\n"
        "x,bad,200,id first\r\n"
        "2,no-at,30,email\r\n"
        "1,a@b.c,30,duplicate id\r\n"
        "3,a@@b,30,two ats\r\n"
        "4,ü@é.de,151,age\r\n"
        "5,@b.c,30,empty local\r\n"
        "6,a@b.c,0,ok\r\n"
        "0,a@b.c,1,zero id\r\n"
        "7,a@b.c,-1,negative\r\n"
    ))
    assert validate_file(path) == 8
    assert capsys.readouterr().out.splitlines() == [
        "row 2: id", "row 3: email", "row 4: id", "row 5: email", "row 6: age",
        "row 7: email", "row 9: id", "row 10: age", "8 bad rows"]


def test_column_order_in_the_file_does_not_matter_and_str_paths_work(tmp_path, capsys):
    path = _write(tmp_path, "age,email,id\n150,x@y,1\n5,x@y,2\n")
    assert validate_file(str(path)) == 0
    assert capsys.readouterr().out == "0 bad rows\n"


def test_a_missing_column_raises_a_value_error(tmp_path):
    with pytest.raises(ValueError):
        validate_file(_write(tmp_path, "id,email\n1,a@b\n"))
