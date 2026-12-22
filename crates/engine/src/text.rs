use crate::pass::Bound;
use crate::render::Renderer;
use crate::world::World;
pub struct Text { pub size: [f32; 2], pub offset: [f32; 2] }
impl Text {
    pub fn new(_: &mut Renderer, _: &World, _: usize) -> crate::Result<Self> { Err("text comes next".into()) }
    pub fn update(&mut self, _: &mut Renderer, _: &World, _: usize) -> crate::Result<bool> { Ok(false) }
    pub fn bound(&self) -> Bound { unreachable!() }
}
