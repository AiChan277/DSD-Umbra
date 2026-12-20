// M7-04 Rig Editor UI smoke script: builds a two-bone wayang arm rig, binds mesh,
// poses both bones, keyframes the pose, and validates the serialized RON.
new_project("rig_m7");
let upper = rig_add_bone("upper_arm", -1, 0.0, 0.0, 40.0);
let lower = rig_add_bone("forearm", upper, 40.0, 0.0, 40.0);
rig_bind();
rig_pose_bone(upper, -25.0);
rig_pose_bone(lower, 45.0);
rig_key_pose(upper, 0.0);
rig_key_pose(lower, 12.0);
let ron_s = rig_ron();
check(ron_s.contains("upper_arm"), "rig RON must contain upper_arm");
check(ron_s.contains("forearm"), "rig RON must contain forearm");
check(ron_s.contains("45.0"), "rig RON must contain posed forearm angle 45.0");
print("rig_editor ok");
