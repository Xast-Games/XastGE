use flecs_ecs::macros::Component;
use glam::Vec3;

#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct Character {
    pub radius: f32,
    pub height: f32,
    pub gravity: f32,
    pub jump_height: f32,
    pub step_height: f32,
}

impl Character {
    pub fn jump_speed(&self) -> f32 {
        (2.0 * self.gravity * self.jump_height).max(0.0).sqrt()
    }

    pub fn eye_height(&self) -> f32 {
        self.height * 0.92
    }
}

#[derive(Component, Debug, Clone, Copy, Default, PartialEq)]
pub struct CharacterInput {
    pub walk: Vec3,
    pub jump: bool,
}

#[derive(Component, Debug, Clone, Copy, Default, PartialEq)]
pub struct CharacterState {
    pub vertical_speed: f32,
    pub grounded: bool,
}
