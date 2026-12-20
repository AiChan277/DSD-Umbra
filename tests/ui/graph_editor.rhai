// M6-08 Graph Editor smoke test: creates a keyframed curve, edits Bezier handles,
// verifies ease presets, Frame All, RON export, and evaluated values.
new_project("graph_editor_m6");
graph_add_key("puppet.x", 0.0, 0.0);
graph_add_key("puppet.x", 30.0, 90.0);
graph_set_handle("puppet.x", 0, 0.0, 0.0, 10.0, 30.0, false);
graph_set_handle("puppet.x", 1, -10.0, -30.0, 0.0, 0.0, false);
graph_frame_all();
let mid = graph_eval("puppet.x", 15.0);
check((mid - 45.0).abs() < 0.01, "linear Bezier handle midpoint should equal 45.0, got " + mid);
graph_ease("puppet.x", 0, "constant");
let held = graph_eval("puppet.x", 15.0);
check((held - 0.0).abs() < 0.01, "constant hold should equal 0.0, got " + held);
let ron_text = graph_curve_ron("puppet.x");
check(ron_text.contains("puppet.x"), "RON export must contain curve name");
check(ron_text.contains("Constant"), "RON export must contain Constant interpolation");
print("graph_editor ok");
