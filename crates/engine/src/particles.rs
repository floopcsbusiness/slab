use crate::render::Renderer;
use crate::world::World;
pub struct Particles;
impl Particles {
    pub fn build(_: &mut Renderer, _: &World, _: usize) -> crate::Result<Self> { Ok(Self) }
    pub fn draw(&mut self, _: &mut Renderer, _: &World, _: usize) {}
}
