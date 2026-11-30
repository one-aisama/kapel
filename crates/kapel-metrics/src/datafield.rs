//! String data fields of journal events: present only when a string that is not blank.

/// The string at `key` of the event's data; `None` when missing, not a string or empty after trim.
pub(crate) fn text_field<'a>(event: &'a kapel_journal::Recorded, key: &str) -> Option<&'a str> {
    let value = event.event().data.as_ref()?.get(key)?.as_str()?;
    (!value.trim().is_empty()).then_some(value)
}
