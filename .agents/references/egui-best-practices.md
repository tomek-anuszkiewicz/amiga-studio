# egui implementation practices

Apply to native and browser GUI work. Read the affected requirements in the
[GUI specification](../../Obsidian/Amiga/Design/Application/GUI.md) and
[Debugger specification](../../Obsidian/Amiga/Design/Application/Debugger.md).
Use the [GUI criteria](gui-criteria.md) for detailed hover help and visual review.

## Visible view ownership

Start at the [layout tree](../../crates/gui/src/layout/). Give session manager,
Game and Developer Studio each a directory for its composition, tabs, panels
and dialogs. Organize a renderer by what the user sees and does. Put widgets
shared by multiple views under `layout/` when those views use the same
presentation and interaction. Each caller supplies its own state and handles
its own actions.

Game and Studio each own their toolbar, dialogs, screen renderer, display
texture and palette, including when those elements look alike. The application
coordinates host input and polling and supplies the current image to the active
view. Preserve the order of per-view input, dialogs, capture and presentation.
Keep machine commands, drafts, launch preparation and file operations in the
components that carry out those actions. The [architecture review checks which
component owns each part of the view](architecture-criteria.md#gui-layout-ownership).

## Host execution and presentation

- Run the machine in bounded slices on its native thread or browser Web Worker.
  Schedule slices independently of GUI repaints. Keep UI callbacks, observers,
  channels, async runtimes and shared threading handles out of core chips.
  Host synchronization follows the approved
  [Clippy permissions](../../tools/verify/check/clippy_permissions.json).
- Try shared locks without waiting. Take at most one published image per UI
  frame. Convert its pixels to owned presentation data and release the image
  before uploading the active texture. Reuse that data on repeated layout
  passes. Keep the component running the emulated machine free to process
  controls while the GUI holds an image.
- Wake the GUI for images, replies and shutdown. Park the native worker when
  work is idle and yield to browser messages between slices. Keep an idle GUI
  from repeatedly sending clock commands and requesting repaints.
- Send changes to the running machine as typed commands, in order. Each reply
  carries its own data. Process replies asynchronously and discard replies
  tagged for an older generation.
  Update file history and success feedback after the corresponding operation
  succeeds.
- Prepare coherent inspector data when stopped. Keep using the prepared values,
  labels and visible rows during continuous Run and while Pause is pending.
  Skip inspector requests and rendering in Game. Keep file operations and
  widget state on the host side of the machine boundary.

## Drawing and interaction

- Use logical points and relative layout dimensions for text and controls.
  Let eframe apply desktop scale and browser pixel ratio. Use host physical
  pixels for fixed Amiga image scales and follow the filtering, alignment and
  clipping in the [scaling contract](../../Obsidian/Amiga/Design/Application/GUI.md#scaling-and-appearance).
- Use named [color roles](../../crates/gui/src/theme/tokens.rs) for surfaces,
  text and state cues. Each session view applies its own palette and keeps
  the meaning of each role stable across its theme choices.
- egui rebuilds the interface on each pass. Avoid heap allocation and expensive
  formatting in inner drawing loops. Use prepared labels, stack buffers and
  static strings. Draw large collections through visible row ranges, using
  `ScrollArea::show_rows` for uniform rows and indexed access into prepared data.
- Attach help to each inspectable or interactive element according to the
  [contextual help requirements](../../Obsidian/Amiga/Design/Application/GUI.md#contextual-help).
  Keep detailed tooltip layout inside the hover callback.
- Cover interactions with headless integration tests. Reproduce an interaction
  defect before editing. Inspect captured images for layout and resize changes
  and verify the affected interaction. Report automated test results and visual
  observations separately.
