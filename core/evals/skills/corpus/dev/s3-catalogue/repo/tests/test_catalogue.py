import pytest

from shelf.catalogue import Catalogue
from shelf.errors import DuplicateBook, UnknownBook
from shelf.models import Book

HOBBIT = Book("1", "The Hobbit", ("J. R. R. Tolkien",), 1937, ("fantasy",))
EMMA = Book("2", "Émma", ("Jane Austen",), 1815)


def test_add_get_remove():
    cat = Catalogue([HOBBIT])
    assert cat.get("1") is HOBBIT and "1" in cat and len(cat) == 1
    with pytest.raises(DuplicateBook):
        cat.add(HOBBIT)
    assert cat.remove("1") is HOBBIT
    with pytest.raises(UnknownBook):
        cat.get("1")


def test_title_lookup_folds_accents_and_case():
    cat = Catalogue([HOBBIT, EMMA])
    assert cat.find_by_title("emma") == [EMMA]
    assert cat.find_by_title("HOB") == [HOBBIT]
