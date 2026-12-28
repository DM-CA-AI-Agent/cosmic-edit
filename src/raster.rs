// SPDX-License-Identifier: GPL-3.0-only

//! Draws the visible part of a document into an image, with the text layout the
//! editor itself uses, so that what is clicked is what is seen.

use std::sync::Arc;

use cosmic_text::{Color, Edit, FontSystem, SwashCache};
use gpui::RenderImage;

use crate::document::Document;

/// Pixels in the blue-green-red-alpha order the GPU wants.
struct Canvas {
    pixels: Vec<u8>,
    width: i32,
    height: i32,
}

impl Canvas {
    /// Blends a rectangle of `color` over what is there.
    fn fill(&mut self, x: i32, y: i32, width: u32, height: u32, color: Color) {
        let alpha = u32::from(color.a());
        if alpha == 0 {
            return;
        }
        let source = [color.b(), color.g(), color.r()];
        let right = x.saturating_add_unsigned(width).min(self.width);
        let bottom = y.saturating_add_unsigned(height).min(self.height);
        for row in y.max(0)..bottom {
            for column in x.max(0)..right {
                let at = (row * self.width + column) as usize * 4;
                let pixel = &mut self.pixels[at..at + 4];
                for (below, above) in pixel.iter_mut().zip(source) {
                    *below = ((u32::from(above) * alpha + u32::from(*below) * (255 - alpha)) / 255)
                        as u8;
                }
                pixel[3] = (alpha + u32::from(pixel[3]) * (255 - alpha) / 255) as u8;
            }
        }
    }
}

/// The text, selection and cursor of `document`, `width` by `height` device pixels,
/// on a transparent ground. The line the cursor is on is tinted when `highlight`.
pub fn draw(
    document: &mut Document,
    fonts: &mut FontSystem,
    swash: &mut SwashCache,
    width: u32,
    height: u32,
    highlight: bool,
) -> Option<Arc<RenderImage>> {
    let mut canvas = Canvas {
        pixels: vec![0; width as usize * height as usize * 4],
        width: width as i32,
        height: height as i32,
    };
    let editor = &mut document.editor;
    if highlight {
        let tint = editor.theme().settings.line_highlight;
        let cursor = editor.cursor();
        if let Some(tint) = tint {
            let tint = Color::rgba(tint.r, tint.g, tint.b, tint.a);
            editor.with_buffer(|buffer| {
                for run in buffer.layout_runs().filter(|run| run.line_i == cursor.line) {
                    canvas.fill(0, run.line_top as i32, width, run.line_height as u32, tint);
                }
            });
        }
    }
    let scroll = editor.with_buffer(|buffer| buffer.scroll().horizontal) as i32;
    editor.draw(fonts, swash, |x, y, width, height, color| {
        canvas.fill(x - scroll, y, width, height, color)
    });
    editor.set_redraw(false);
    let image = image::RgbaImage::from_raw(width, height, canvas.pixels)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(image)])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filling_is_clipped_to_the_canvas_and_blends() {
        let mut canvas = Canvas {
            pixels: vec![0; 2 * 2 * 4],
            width: 2,
            height: 2,
        };
        canvas.fill(-1, 1, 10, 10, Color::rgba(200, 100, 50, 255));
        assert_eq!(canvas.pixels[..8], [0; 8]);
        assert_eq!(canvas.pixels[8..12], [50, 100, 200, 255]);
        canvas.fill(0, 1, 1, 1, Color::rgba(0, 0, 0, 128));
        assert_eq!(canvas.pixels[8..12], [24, 49, 99, 255]);
    }
}
