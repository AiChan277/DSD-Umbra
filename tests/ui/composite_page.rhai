// M6-10 Composite page smoke test: switches to Composite page (Shift+5 slot),
// adds Backdrop + PlanarXf + LayerMerge, wires ClipIn -> PlanarXf -> LayerMerge -> ClipOut,
// arranges graph, and verifies RON structure.
new_project("composite_m6");
command("page.composite");
comp_add_node("Backdrop", "Bg");
comp_add_node("PlanarXf", "Xf");
comp_add_node("LayerMerge", "Merge");
comp_connect("ClipIn", "Xf", 0);
comp_connect("Bg", "Merge", 0);
comp_connect("Xf", "Merge", 1);
comp_connect("Merge", "ClipOut", 0);
comp_arrange();
let ron_s = comp_graph_ron();
check(ron_s.contains("PlanarXf"), "Composite graph must contain PlanarXf");
check(ron_s.contains("LayerMerge"), "Composite graph must contain LayerMerge");
print("composite_page ok");
