use glam::Vec2;

/// Mouse buttons tracked by the 3D viewport gesture state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewportButton {
    Left,
    Middle,
    Right,
}

/// Click-vs-drag disambiguation state machine.
/// Design rule: never decide click vs. drag on press; only enter `Dragging` once
/// pointer movement exceeds a DPI-scaled threshold. Right-drag zoom never opens a menu,
/// and left-drag rotation never clears selection.
#[derive(Debug, Clone, Copy, Default)]
pub enum PointerGesture {
    #[default]
    Idle,
    Pressed {
        button: ViewportButton,
        origin_px: Vec2,
    },
    Dragging {
        button: ViewportButton,
        last_px: Vec2,
    },
}

#[derive(Debug, Clone, Copy)]
pub enum GestureAction {
    None,
    Rotate(Vec2),
    Pan(Vec2),
    ZoomDelta(f32),
    LeftClick(Vec2),
    RightClick(Vec2),
}

impl PointerGesture {
    /// Logical pixel threshold before a press turns into a drag.
    pub const DRAG_THRESHOLD_PX: f32 = 4.0;

    pub fn on_press(&mut self, button: ViewportButton, pos_px: Vec2) {
        *self = Self::Pressed {
            button,
            origin_px: pos_px,
        };
    }

    pub fn on_move(&mut self, pos_px: Vec2) -> GestureAction {
        match *self {
            Self::Idle => GestureAction::None,
            Self::Pressed { button, origin_px } => {
                if pos_px.distance(origin_px) >= Self::DRAG_THRESHOLD_PX {
                    let delta = pos_px - origin_px;
                    *self = Self::Dragging {
                        button,
                        last_px: pos_px,
                    };
                    Self::drag_action(button, delta)
                } else {
                    GestureAction::None
                }
            }
            Self::Dragging { button, last_px } => {
                let delta = pos_px - last_px;
                *self = Self::Dragging {
                    button,
                    last_px: pos_px,
                };
                Self::drag_action(button, delta)
            }
        }
    }

    pub fn on_release(&mut self, pos_px: Vec2) -> GestureAction {
        let prev = std::mem::replace(self, Self::Idle);
        match prev {
            Self::Pressed {
                button: ViewportButton::Left,
                ..
            } => GestureAction::LeftClick(pos_px),
            Self::Pressed {
                button: ViewportButton::Right,
                ..
            } => GestureAction::RightClick(pos_px),
            _ => GestureAction::None,
        }
    }

    pub fn is_capturing(&self) -> bool {
        !matches!(self, Self::Idle)
    }

    fn drag_action(button: ViewportButton, delta: Vec2) -> GestureAction {
        match button {
            ViewportButton::Left => GestureAction::Rotate(delta),
            ViewportButton::Middle => GestureAction::Pan(delta),
            ViewportButton::Right => GestureAction::ZoomDelta(delta.y),
        }
    }
}
