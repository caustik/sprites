//! Local collision geometry, shared by every instance of a pack.
//! Rectangles use exclusive right and bottom edges, like desktop windows.

use anyhow::Result;
use image::{Limits, RgbaImage};

use crate::terrain::Rect;

pub(crate) struct Shape {
    pub bounds: Option<Rect>,
    pub parts: Vec<Rect>,
    pub pixel_size: u32,
}

impl Shape {
    pub fn new(pixel_size: u32) -> Self {
        Self { bounds: None, parts: Vec::new(), pixel_size }
    }

    pub fn add(&mut self, rect: Rect, budget: &mut Limits) -> Result<()> {
        budget.reserve_usize(size_of::<Rect>())?;
        let bounds = self.bounds.get_or_insert(rect);
        bounds.left = bounds.left.min(rect.left);
        bounds.top = bounds.top.min(rect.top);
        bounds.right = bounds.right.max(rect.right);
        bounds.bottom = bounds.bottom.max(rect.bottom);
        self.parts.push(rect);
        Ok(())
    }

    // Keep every solid run, including both sides of a hole. Equal runs on
    // consecutive rows coalesce, so an enlarged pixel still costs one box.
    pub fn trace(&mut self, image: &RgbaImage, budget: &mut Limits) -> Result<()> {
        let mut previous = Vec::<usize>::new();
        let mut current = Vec::new();
        for (y, row) in image.rows().enumerate() {
            let mut last = previous.iter().copied().peekable();
            let mut start = None;
            for (x, solid) in row.map(|pixel| pixel[3] != 0).chain([false]).enumerate() {
                if solid {
                    start.get_or_insert(x);
                    continue;
                }
                let Some(left) = start.take() else { continue };
                let rect = Rect { left: left as f64, right: x as f64, top: y as f64, bottom: (y + 1) as f64 };
                while last.next_if(|&i| self.parts[i].left < rect.left).is_some() {}
                if let Some(i) = last.next_if(|&i| self.parts[i].left == rect.left && self.parts[i].right == rect.right) {
                    self.parts[i].bottom = rect.bottom;
                    self.bounds.as_mut().unwrap().bottom = rect.bottom;
                    current.push(i);
                } else {
                    current.push(self.parts.len());
                    self.add(rect, budget)?;
                }
            }
            std::mem::swap(&mut previous, &mut current);
            current.clear();
        }
        Ok(())
    }
}
