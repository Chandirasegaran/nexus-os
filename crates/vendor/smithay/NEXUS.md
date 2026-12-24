# smithay 0.7.1, vendored

From crates.io, unchanged except (examples and benches left out):

- `SelectionHandler::selection_allowed(client)`: asked before a clipboard offer
  is read (`wayland/selection/offer.rs`) and before a data-control client sets
  one (`wlr_data_control/device.rs`, `ext_data_control/device.rs`). Upstream
  has no way to refuse either, and nothing may read or set the clipboard while
  the screen is locked or the secure prompt is open.
- `TouchInternal::cancel` (`input/touch/mod.rs`): drop the `current >= pending`
  guard so touches that already received `wl_touch.frame` still get
  `wl_touch.cancel` when cancelled later (e.g., on multi-finger gesture entry).

Drop this copy when upstream can do that.
