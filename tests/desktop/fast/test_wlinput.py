"""The keys the harness types text with, and the chord `wtype` is given."""

import string

import pytest
from bxdesktop import wlinput

pytestmark = pytest.mark.fast


def test_a_chord_is_the_modifiers_held_around_its_last_key():
    assert wlinput.wtype_argv(("Control_L", "a")) == ["wtype", "-M", "ctrl", "-k", "a", "-m", "ctrl"]
    assert wlinput.wtype_argv(("Return",)) == ["wtype", "-k", "Return"]


def test_letters_digits_and_the_unshifted_marks_are_single_keys():
    assert wlinput.strokes("ab 1\n") == [("a", False), ("b", False), ("space", False), ("1", False), ("Return", False)]
    assert wlinput.strokes("-=[]\\;',./`\t") == [
        (name, False)
        for name in (
            "minus", "equal", "bracketleft", "bracketright", "backslash", "semicolon", "apostrophe", "comma", "period",
            "slash", "grave", "Tab",
        )
    ]  # fmt: skip


def test_capitals_and_shifted_marks_are_their_key_with_shift():
    assert wlinput.strokes("Ab!") == [("a", True), ("b", False), ("1", True)]
    assert wlinput.strokes('"?') == [("apostrophe", True), ("slash", True)]


def test_every_printable_ascii_character_has_a_key():
    typed = string.ascii_letters + string.digits + string.punctuation + " \n\t"
    assert wlinput.strokes(typed) is not None and len(wlinput.strokes(typed)) == len(typed)


def test_a_character_the_us_layout_has_no_key_for_is_left_to_wtype():
    assert wlinput.strokes("café") is None
    assert wlinput.strokes("a\u2014b") is None
