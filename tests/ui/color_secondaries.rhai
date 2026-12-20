// M5 Verification Gate 4: exercise Color page secondaries UI actions
// (`umbra-app --release -- --gui-smoke --offscreen --script tests/ui/color_secondaries.rhai`).

new_project("Color Secondaries");
import_media("../golden/expected/solid_grey_f0.png");
command("timeline.new_timeline");
source("solid_grey_f0.png", 0, 47);
playhead(0);
command("edit.insert");
command("page.color");

// Add a circular Power Window node and verify it appears in the graph.
select_color_node(1);
command("color.add_serial_cpw");
let with_win = color_graph_ron();
check(with_win.contains("windows: 1"), "circular power window node created");

// Toggle highlight, B/W highlight, grab still, toggle wipe, enhanced viewer, unmix.
command("color.highlight");
command("color.highlight_bw");
command("color.highlight_bw");
command("color.grab_still");
command("color.split_wipe");
command("color.split_wipe");
command("color.enhanced_viewer");
command("color.unmix");

// Undo / redo power window creation.
command("app.undo");
let undone = color_graph_ron();
check(!undone.contains("windows: 1"), "undo removed power window node");
command("app.redo");
check(color_graph_ron().contains("windows: 1"), "redo restored power window node");

print("color_secondaries: ok");
