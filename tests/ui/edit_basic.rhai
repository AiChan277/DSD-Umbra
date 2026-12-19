// M3 Verification Gate 5: import, insert, trim, blade, transition and undo through the GUI command
// dispatcher (`umbra-app --gui-smoke --script tests/ui/edit_basic.rhai`). Paths are relative to
// this file. The two stills are committed golden images, so the gate needs no generated media.

fn video(clips) {
    clips.filter(|c| c.track == "V1")
}

new_project("Gate 5");
import_media("../golden/expected/solid_grey_f0.png");
import_media("../golden/expected/text_title_f0.png");
command("timeline.new_timeline");

// Insert 48 frames of the grey still at 0, then 24 frames of the title at 48.
source("solid_grey_f0.png", 0, 47);
playhead(0);
command("edit.insert");
source("text_title_f0.png", 0, 23);
playhead(48);
command("edit.insert");
let v = video(clips());
check(v.len() == 2, "two clips after the inserts");
check(v[0].start == 0 && v[0].duration == 48, "grey clip at 0 for 48 frames");
check(v[1].start == 48 && v[1].duration == 24, "title clip at 48 for 24 frames");

// Ripple trim the grey tail one frame left: the title follows.
select_edit(0, 0, "tail");
command("edit.nudge_left");
let v = video(clips());
check(v[0].duration == 47 && v[1].start == 47, "ripple trim moved the cut to 47");
command("edit.deselect_all");

// Blade the grey clip at 20.
playhead(20);
command("edit.blade");
let v = video(clips());
check(v.len() == 3 && v[1].start == 20, "blade split the grey clip at 20");

// Cross dissolve at the cut nearest the playhead (47).
playhead(46);
command("edit.add_transition");
let v = video(clips());
check(v[1].transitions == 1 && v[2].transitions == 1, "transition at the grey/title cut");

// Undo the transition and the blade.
command("app.undo");
check(video(clips())[1].transitions == 0, "undo removed the transition");
command("app.undo");
check(video(clips()).len() == 2, "undo joined the blade");
let h = history();
check(h.len() == 6, "two imports, new timeline, two inserts and the trim remain: " + h);

print("edit_basic: ok");
