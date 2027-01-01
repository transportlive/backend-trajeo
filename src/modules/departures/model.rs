//! What is known of a departure is the `Outlook` of `vehicles::model`.

/// Which departures, for a stop or a screen.
pub struct Wanted<'a> {
    /// Platforms, the preferred one first.
    pub platforms: &'a [u32],
    pub limit: usize,
    /// Lines, by index in the timetable.
    pub is_line: &'a dyn Fn(u32) -> bool,
    /// A trip that serves several of the platforms is told once, at the preferred
    /// one that it has not left yet.
    pub is_once: bool,
}
