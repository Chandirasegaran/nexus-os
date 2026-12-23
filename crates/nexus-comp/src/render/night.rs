//! The night light: everything on a screen multiplied by a warmer white. It
//! is drawn only on screens, never into screenshots, and costs nothing while
//! nothing changes.

use smithay::{
    backend::renderer::{
        Color32F,
        element::{Element, Id, Kind, RenderElement},
        gles::{GlesError, GlesFrame, GlesRenderer, ffi},
        utils::CommitCounter,
    },
    utils::{Buffer, Physical, Rectangle, Scale},
};

#[derive(Debug, Clone)]
pub struct Tint {
    pub id: Id,
    pub commit: CommitCounter,
    pub area: Rectangle<i32, Physical>,
    pub white: [f32; 3],
}

impl Element for Tint {
    fn id(&self) -> &Id {
        &self.id
    }

    fn current_commit(&self) -> CommitCounter {
        self.commit
    }

    fn src(&self) -> Rectangle<f64, Buffer> {
        Rectangle::from_size((1.0, 1.0).into())
    }

    fn geometry(&self, _: Scale<f64>) -> Rectangle<i32, Physical> {
        self.area
    }

    fn kind(&self) -> Kind {
        Kind::Unspecified
    }
}

impl RenderElement<GlesRenderer> for Tint {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        _: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        _: &[Rectangle<i32, Physical>],
    ) -> Result<(), GlesError> {
        let [r, g, b] = self.white;
        // SAFETY: plain state changes on the current context, put back below.
        frame.with_context(|gl| unsafe {
            gl.Enable(ffi::BLEND);
            gl.BlendFuncSeparate(ffi::DST_COLOR, ffi::ZERO, ffi::ZERO, ffi::ONE);
        })?;
        let drawn = frame.draw_solid(dst, damage, Color32F::new(r, g, b, 1.0));
        // SAFETY: as above; this is what the renderer set.
        frame.with_context(|gl| unsafe {
            gl.BlendFunc(ffi::ONE, ffi::ONE_MINUS_SRC_ALPHA);
        })?;
        drawn
    }
}
