from __future__ import annotations

import struct
import uuid
from types import SimpleNamespace

import pytest

from backend.app.pst import render
from backend.app.pst.props import (
    PS_PUBLIC_STRINGS,
    PSETID_ADDRESS,
    as_text,
    filetime_to_datetime,
    float_of,
    looks_like_email,
    named_property_ids,
    properties,
)
from backend.app.pst.reader import (
    _address_label,
    _header_addresses,
    _query_parts,
    _recipient_addresses,
    _split_display_list,
)
from backend.app.pst.recurrence import parse_recurrence
from backend.app.pst.thread import assign_thread_keys, conversation_key, normalize_subject


def test_as_text_decodes_utf8_before_utf16() -> None:
    assert as_text(b"<html>Hello</html>") == "<html>Hello</html>"


def test_as_text_handles_utf16_with_bom() -> None:
    assert as_text("\ufeffHello".encode("utf-16-le")) == "Hello"


def test_as_text_handles_utf16_without_bom() -> None:
    assert as_text("Subject".encode("utf-16-le")) == "Subject"


def test_as_text_handles_cp1252() -> None:
    assert as_text("Caf\xe9".encode("cp1252")) == "Caf\xe9"


def test_as_text_ignores_trailing_nul_on_short_ascii() -> None:
    assert as_text(b"{\\rtf1\\ansi Hello}\x00") == "{\\rtf1\\ansi Hello}"
    assert as_text(b"\x00\x00") == ""


def test_filetime_round_trip() -> None:
    value = 133724121740000000
    assert filetime_to_datetime(value) is not None
    assert filetime_to_datetime(0) is None
    assert filetime_to_datetime(None) is None


def test_looks_like_email() -> None:
    assert looks_like_email("user@example.com")
    assert not looks_like_email("/O=EXCHANGELABS/OU=EXCHANGE/CN=RECIPIENTS")


def test_normalize_subject_strips_reply_prefixes() -> None:
    assert normalize_subject("Re: Fwd:  Budget  review ") == "budget review"
    assert normalize_subject("Accepted: Budget review") == "budget review"
    assert normalize_subject("[External] Budget review") == "budget review"


def test_query_parts_supports_quoted_phrases() -> None:
    terms, phrases = _query_parts('"year-end review" certification')
    assert terms == ["certification"]
    assert phrases == ["year-end review"]

    terms, phrases = _query_parts("plain words")
    assert terms == ["plain", "words"]
    assert phrases == []


def test_header_addresses_keeps_quoted_names_intact() -> None:
    headers = (
        'To: "Bandaru, Vinay" <vinay@example.com>, "Bhise, Vikram" <vikram@example.com>,\r\n'
        "DL Team <team@example.com>\r\n"
        "Subject: Hello\r\n"
    )
    assert _header_addresses(headers, "To") == [
        '"Bandaru, Vinay" <vinay@example.com>',
        '"Bhise, Vikram" <vikram@example.com>',
        "DL Team <team@example.com>",
    ]


def test_address_label_keeps_name_and_address() -> None:
    assert _address_label("R, Vishal", "vishal@example.com") == '"R, Vishal" <vishal@example.com>'
    assert _address_label("vishal@example.com", "vishal@example.com") == "vishal@example.com"
    assert _address_label("", "vishal@example.com") == "vishal@example.com"


class _FakeRecipient:
    def __init__(self, name: str, email: str, kind: int) -> None:
        self.number_of_entries = 3
        self._entries = [
            SimpleNamespace(entry_type=0x3001 << 16, data_as_string=name, data=None),
            SimpleNamespace(entry_type=0x39FE << 16, data_as_string=email, data=None),
            SimpleNamespace(entry_type=0x0C15 << 16, data_as_string=None, data_as_integer=kind),
        ]

    def get_entry(self, index: int):
        return self._entries[index]


def _fake_message(recipients: list[_FakeRecipient]):
    table = SimpleNamespace(
        number_of_recipients=len(recipients),
        get_recipient=lambda index: recipients[index],
    )
    return SimpleNamespace(recipients=table)


def test_recipient_addresses_split_to_and_cc() -> None:
    message = _fake_message(
        [
            _FakeRecipient("Alice", "alice@example.com", 1),
            _FakeRecipient("Bob", "bob@example.com", 2),
            _FakeRecipient("Secret", "secret@example.com", 3),
        ]
    )
    to, cc = _recipient_addresses(message)
    assert to == ['"Alice" <alice@example.com>']
    assert cc == ['"Bob" <bob@example.com>'], "Bcc recipients must not leak into To or Cc"


def test_recipient_addresses_tolerate_missing_table() -> None:
    assert _recipient_addresses(SimpleNamespace()) == ([], [])


def test_recipient_properties_read_bare_entries() -> None:
    """Recipients expose entries, not record sets; properties() must still work."""
    entry = SimpleNamespace(entry_type=0x39FE << 16, data_as_string="a@example.com", data=None)
    recipient = SimpleNamespace(number_of_entries=1, get_entry=lambda index: entry)
    assert properties(recipient) == {0x39FE: {"data_as_string": "a@example.com"}}


def test_display_list_splits_on_semicolons_only() -> None:
    assert _split_display_list("G, Yuvanath; Paul, Moumita") == ["G, Yuvanath", "Paul, Moumita"]
    assert _split_display_list("Subba Rayudu K, VG") == ["Subba Rayudu K, VG"]


def test_sanitize_html_drops_css_and_attribute_image_urls() -> None:
    markup = (
        '<div style="background: url(https://tracker.example/bg.png); color: red">x</div>'
        '<table background="https://tracker.example/table.png"><tr>'
        '<td background="https://tracker.example/cell.png">y</td></tr></table>'
    )
    cleaned = render.sanitize_html(markup, {}, "http://127.0.0.1")
    assert "tracker.example" not in cleaned
    assert "url(" not in cleaned
    assert "color: red" in cleaned


def test_sanitize_html_removes_style_and_script_contents() -> None:
    markup = (
        "<html><head><title>Shared file</title><style>.headerBackgroundMsoTable {"
        " width: 100%; } @font-face { src: url(https://example.com/font.woff2); }"
        "</style></head><body><p>Hello</p><script>alert('x')</script></body></html>"
    )
    cleaned = render.sanitize_html(markup, {}, "http://127.0.0.1")
    assert "headerBackgroundMsoTable" not in cleaned
    assert "@font-face" not in cleaned
    assert "alert" not in cleaned
    assert "Hello" in cleaned


def test_conversation_key_groups_replies_and_separates_items() -> None:
    first = conversation_key("Budget review", "Budget review", "m1", "mail")
    reply = conversation_key("Budget review", "Re: Budget review", "m2", "mail")
    other = conversation_key("Payroll", "Payroll", "m3", "mail")
    appointment = conversation_key("Budget review", "Budget review", "m4", "appointment")
    no_subject_a = conversation_key("", "(No subject)", "m5", "mail")
    no_subject_b = conversation_key("", "(No subject)", "m6", "mail")
    assert first == reply
    assert first != other
    assert appointment == "solo:m4"
    assert no_subject_a == "solo:m5"
    assert no_subject_b == "solo:m6"
    assert no_subject_a != no_subject_b


def test_split_quoted_text_uses_strong_markers_only() -> None:
    body = "Sounds good.\n\nOn Tue, May 5, 2026 at 10:00 AM, Alice wrote:\n> old text"
    main, quoted = render.split_quoted_text(body)
    assert main == "Sounds good."
    assert "Alice wrote" in quoted

    divider = "Regards\n\n________________________________\nJoin the meeting"
    main, quoted = render.split_quoted_text(divider)
    assert quoted == ""
    assert main == divider


def test_split_quoted_html_finds_outlook_quote() -> None:
    markup = (
        "<div>Latest reply</div>"
        '<div id="appendonly"><div>From: Alice</div><div>Sent: Monday</div>'
        "<div>Older text</div></div>"
    )
    main, quoted = render.split_quoted_html(markup)
    assert "Latest reply" in main
    assert "appendonly" not in main
    assert "Older text" in quoted


def test_split_quoted_html_finds_from_block() -> None:
    markup = (
        "<div><p>Thanks</p></div>"
        "<div><p>From: Bob</p><p>Sent: Tuesday</p><p>Earlier message</p></div>"
    )
    main, quoted = render.split_quoted_html(markup)
    assert "Thanks" in main
    assert "Earlier message" in quoted


def test_sanitize_html_blocks_remote_images_and_scripts() -> None:
    markup = (
        '<div class="modal-backdrop sidebar"><script>alert(1)</script>'
        '<img class="evil" src="https://tracker.example/pixel.png">'
        '<img class="evil" src="cid:logo"></div>'
    )
    result = render.sanitize_html(markup, {"logo": "a0"}, "/api/messages/m1/attachments")
    assert "<script" not in result
    assert "modal-backdrop" not in result
    assert "evil" not in result
    assert 'class="remote-image"' in result
    assert "tracker.example" in result
    assert 'data-remote-src="https://tracker.example/pixel.png"' in result
    assert "/api/messages/m1/attachments/a0/content" in result


@pytest.mark.parametrize(
    "source",
    [
        "HTTPS://tracker.example/pixel.png",
        "  https://tracker.example/pixel.png",
        "\n\tHTTP://tracker.example/pixel.png",
        "ht\ntps://tracker.example/pixel.png",
        "http:/tracker.example/pixel.png",
        "https:tracker.example/pixel.png",
        r"\\tracker.example\pixel.png",
        "//tracker.example/pixel.png",
    ],
)
def test_sanitize_html_blocks_disguised_remote_images(source: str) -> None:
    cleaned = render.sanitize_html(f'<img src="{source}">', {}, "http://127.0.0.1")
    assert "data-remote-src=" in cleaned
    assert " src=" not in cleaned


def test_sanitize_html_ignores_message_supplied_remote_hook() -> None:
    cleaned = render.sanitize_html(
        '<img src="https://tracker.example/pixel.png"'
        ' data-remote-src="javascript:alert(1)">',
        {},
        "http://127.0.0.1",
    )
    assert "javascript" not in cleaned.casefold()
    assert 'data-remote-src="https://tracker.example/pixel.png"' in cleaned


def test_sanitize_html_keeps_relative_images() -> None:
    cleaned = render.sanitize_html(
        '<img src="/api/messages/m1/attachments/a0/content">',
        {},
        "http://127.0.0.1",
    )
    assert 'src="/api/messages/m1/attachments/a0/content"' in cleaned
    assert "data-remote-src" not in cleaned


def test_rtf_to_text_extracts_plain_content() -> None:
    rtf = r"{\rtf1\ansi Hello\par World\tab End}"
    assert render.rtf_to_text(rtf) == "Hello\nWorld End"


def test_rtf_to_text_drops_font_and_colour_tables() -> None:
    rtf = (
        r"{\rtf1\ansi"
        r"{\fonttbl{\f0\fnil\fcharset0 Calibri;}{\f1\fnil Arial;}}"
        r"{\colortbl;\red0\green0\blue0;}"
        r"{\*\generator Riched20 10.0;}"
        r"\f0\fs20 Hello there\par Second line}"
    )
    text = render.rtf_to_text(rtf)
    assert text == "Hello there\nSecond line"
    assert "Calibri" not in text
    assert "generator" not in text


def test_rtf_to_text_does_not_split_longer_control_words() -> None:
    rtf = r"{\rtf1\ansi\pard\plain\f0\pararsid9722122 Hello\x00}"
    assert render.rtf_to_text(rtf) == "Hello"


def test_float_of_reads_double_from_typed_value_or_bytes() -> None:
    assert float_of({"data_as_floating_point": 0.75}) == 0.75
    assert float_of({"data": struct.pack("<d", 0.25)}) == 0.25
    assert float_of({"data": b"\x00\x01"}) is None
    assert float_of(None) is None


class _FakeEntry:
    def __init__(self, entry_type: int, data: bytes) -> None:
        self.entry_type = entry_type
        self.data = data


class _FakeRecordSet:
    def __init__(self, entries: list[_FakeEntry]) -> None:
        self._entries = entries
        self.number_of_entries = len(entries)

    def get_entry(self, index: int) -> _FakeEntry:
        return self._entries[index]


class _FakeNameMap:
    def __init__(self, record_set: _FakeRecordSet) -> None:
        self._record_set = record_set

    def get_record_set(self, index: int) -> _FakeRecordSet:
        return self._record_set


class _FakeFile:
    def __init__(self, record_set: _FakeRecordSet) -> None:
        self._record_set = record_set

    def get_name_to_id_map(self) -> _FakeNameMap:
        return _FakeNameMap(self._record_set)


def _string_table(value: str) -> bytes:
    raw = value.encode("utf-16-le")
    return struct.pack("<I", len(raw)) + raw


def test_named_property_ids_resolves_guid_and_string_names() -> None:
    guid_bytes = uuid.UUID(PSETID_ADDRESS).bytes_le
    strings = _string_table("Test Property")
    entries = b"".join(
        [
            # GUID property 0x8083 -> local id 0x81B8.
            struct.pack("<IHH", 0x8083, 6, 0x1B8),
            # String-named property at string-table offset 0 -> local id 0x8500.
            struct.pack("<IHH", 0, 1, 0x500),
        ]
    )
    record_set = _FakeRecordSet(
        [
            _FakeEntry(1, struct.pack("<I", 2)),
            _FakeEntry(2, guid_bytes),
            _FakeEntry(3, entries),
            _FakeEntry(4, strings),
        ]
    )
    mapping = named_property_ids(_FakeFile(record_set))
    assert mapping[(PSETID_ADDRESS, 0x8083)] == 0x81B8
    assert mapping[(PS_PUBLIC_STRINGS, 0)] == 0x8500
    assert mapping[(PS_PUBLIC_STRINGS, "test property")] == 0x8500


def test_to_plain_text_strips_markup() -> None:
    text = render.to_plain_text("<p>Hello <b>world</b></p><p>Second</p>")
    assert "Hello world" in text
    assert "<" not in text


def _record(subject: str, **overrides):
    values = {
        "id": f"m_{subject}",
        "kind": "mail",
        "internet_message_id": f"{subject}@example.com",
        "references": [],
        "sent_at": None,
        "received_at": None,
        "subject": subject,
        "conversation_topic": "",
        "conversation_key": "",
    }
    values.update(overrides)
    return SimpleNamespace(**values)


def test_references_join_replies_whose_subject_changed() -> None:
    root = _record("Budget", id="a", internet_message_id="root@example.com")
    reply = _record(
        "Numbers for Q1",
        id="b",
        internet_message_id="reply@example.com",
        references=["root@example.com"],
    )
    assign_thread_keys([root, reply])
    assert root.conversation_key == reply.conversation_key


def test_references_to_unknown_ids_fall_back_to_subject() -> None:
    orphan = _record(
        "Budget", id="c", internet_message_id="orphan@example.com", references=["missing@example.com"]
    )
    assign_thread_keys([orphan])
    assert orphan.conversation_key == conversation_key("", "Budget", "c", "mail")


def test_non_mail_items_stay_solo() -> None:
    root = _record("Budget", id="d", internet_message_id="d@example.com")
    contact = _record(
        "Budget",
        id="e",
        kind="contact",
        internet_message_id="e@example.com",
        references=["d@example.com"],
    )
    assign_thread_keys([root, contact])
    assert contact.conversation_key == "solo:e"


def test_parse_recurrence_weekly_weekday_list() -> None:
    rule = parse_recurrence("every Tuesday, Wednesday, and Thursday from 14:30 to 15:00")
    assert rule is not None
    assert rule["kind"] == "weekly"
    assert rule["weekdays"] == [2, 3, 4]


def test_parse_recurrence_weekdays_with_effective_and_until() -> None:
    rule = parse_recurrence(
        "Occurs every weekday from 4:15 PM to 4:45 PM effective 11/15/2024 until 12/20/2024."
    )
    assert rule is not None
    assert rule["kind"] == "weekdays"
    assert rule["weekdays"] == [1, 2, 3, 4, 5]
    assert rule["effective"] == "2024-11-15"
    assert rule["until"] == "2024-12-20"


def test_parse_recurrence_daily_and_yearly() -> None:
    daily = parse_recurrence("every day from 14:00 to 15:00")
    assert daily is not None and daily["kind"] == "daily"

    yearly = parse_recurrence(
        "Occurs every December 22 effective 22-12-1601. (UTC+05:30) Chennai"
    )
    assert yearly is not None
    assert yearly["kind"] == "yearly"
    assert yearly["month"] == 12 and yearly["day"] == 22
    assert yearly["effective"] is None


def test_parse_recurrence_keeps_interval() -> None:
    weekly = parse_recurrence("Occurs every 2 weeks on Monday from 09:00 to 09:30")
    assert weekly is not None
    assert weekly["kind"] == "weekly"
    assert weekly["interval"] == 2
    assert weekly["weekdays"] == [1]

    daily = parse_recurrence("every 3 days from 10:00 to 11:00")
    assert daily is not None
    assert daily["kind"] == "daily"
    assert daily["interval"] == 3


def test_parse_recurrence_rejects_unrelated_text() -> None:
    assert parse_recurrence("Project kickoff meeting") is None
    assert parse_recurrence("") is None
