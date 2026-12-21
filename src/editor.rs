//! The file view and modal editor. Filled in by S6 and S7.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

pub struct FileView;

impl FileView {
    pub fn draw(&self, _r: Rect, _buf: &mut Buffer) -> Option<(u16, u16)> {
        None
    }

    pub fn modified(&self) -> bool {
        false
    }
}
