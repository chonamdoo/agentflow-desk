from datetime import date

import pytest

from shelf.catalogue import Catalogue
from shelf.errors import NoCopiesLeft
from shelf.loans import Loans
from shelf.models import Book, Member


def test_checkout_until_no_copies_left():
    loans = Loans(Catalogue([Book("1", "T", ("A",), 2000, copies=1)]))
    loans.register(Member("m", "M"))
    loans.register(Member("n", "N"))
    assert loans.checkout("m", "1", date(2026, 1, 1)) == date(2026, 1, 22)
    assert loans.available("1") == 0
    with pytest.raises(NoCopiesLeft):
        loans.checkout("n", "1", date(2026, 1, 2))
    loans.give_back("m", "1")
    assert loans.available("1") == 1
