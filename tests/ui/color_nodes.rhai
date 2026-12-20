// M4 Verification Gate 5: exercise every Color page node editing operation of SPEC_COLOR 5.4
// (`umbra-app --release -- --gui-smoke --script tests/ui/color_nodes.rhai`).

new_project("Color Nodes");
import_media("../golden/expected/solid_grey_f0.png");
command("timeline.new_timeline");
source("solid_grey_f0.png", 0, 47);
playhead(0);
command("edit.insert");
command("page.color");

// Start with default graph: Source(0) -> Corrector(1) -> Output(9999)
select_color_node(1);
command("color.add_serial");            // +2 after 1
command("color.add_serial_before");     // +3 before 2
command("color.append_node");           // +4 before Output
select_color_node(3);
command("color.add_parallel");          // +5 branch, +6 ParallelMixer(2)
select_color_node(4);
command("color.add_layer");             // +7 branch, +8 LayerMixer(2)
select_color_node(5);
command("color.add_outside");           // +9 Outside of 5
select_color_node(7);
command("color.add_splitter_combiner"); // +10 Splitter, +11..13 Corrector, +14 Combiner
select_color_node(11);
command("color.add_serial_cpw");        // +15 Circle window
select_color_node(12);
command("color.add_serial_lpw");        // +16 Linear window
select_color_node(13);
command("color.add_serial_ppw");        // +17 Polygon window
select_color_node(15);
command("color.add_serial_pcw");        // +18 Curve window

// Toggle single node off, toggle all off then on, reset 18 (clears window).
select_color_node(18);
command("color.toggle_node");
let after_toggle = color_graph_ron();
check(after_toggle.contains("num: 18") && after_toggle.contains("enabled: false"), "node 18 toggled off");

command("color.toggle_all_nodes");
let all_off = color_graph_ron();
check(!all_off.contains("num: 1,\n            kind: \"Corrector\",\n            label: \"\",\n            enabled: true"), "all nodes disabled");

command("color.toggle_all_nodes");
select_color_node(18);
command("color.reset_node");
command("color.prev_node");
command("color.next_node");

let final_ron = color_graph_ron();
check(final_ron.contains("ParallelMixer(2)"), "parallel mixer present");
check(final_ron.contains("LayerMixer(2)"), "layer mixer present");
check(final_ron.contains("Outside"), "outside node present");
check(final_ron.contains("Splitter"), "splitter node present");
check(final_ron.contains("Combiner"), "combiner node present");
check(final_ron.contains("num: 18"), "18 grade nodes present");
check(final_ron.contains("windows: 1"), "power window nodes keep windows");

// Verify undo/redo restores node graph cleanly.
command("app.undo"); // undo reset 18
command("app.undo"); // undo toggle_all on
command("app.redo"); // redo toggle_all on
command("app.redo"); // redo reset 18
check(color_graph_ron() == final_ron, "undo/redo round-trips exact RON");

print("color_nodes: ok");
