//!HOOK NATIVE
//!BIND HOOKED
//!DESC Dolby Vision profile 5 to HDR10

// Profile 5 has no HDR10-compatible base layer: the picture is coded as full-range IPT-PQ-c2.
// This converts it to BT.2020 PQ Y'CbCr (full range), which the rest of the renderer understands.
// Per-scene Dolby trims (RPU) are not applied.

const float m1 = 0.1593017578125, m2 = 78.84375;
const float c1 = 0.8359375, c2 = 18.8515625, c3 = 18.6875;

vec3 pq_to_linear(vec3 x) {
    x = pow(clamp(x, 0.0, 1.0), vec3(1.0 / m2));
    return pow(max(x - c1, 0.0) / (c2 - c3 * x), vec3(1.0 / m1));
}

vec3 linear_to_pq(vec3 x) {
    x = pow(clamp(x, 0.0, 1.0), vec3(m1));
    return pow((c1 + c2 * x) / (1.0 + c3 * x), vec3(m2));
}

// GLSL matrices are listed column by column.
const mat3 ipt_to_lms = mat3(
    1.0, 1.0, 1.0,
    0.0975342, -0.1138916, 0.0325928,
    0.2051992, 0.1331787, -0.6768799);
const mat3 uncrosstalk = mat3(
    1.0425415, -0.0213013, -0.0213013,
    -0.0213013, 1.0425415, -0.0213013,
    -0.0213013, -0.0213013, 1.0425415);
const mat3 lms_to_bt2020 = mat3(
    3.06441879, -0.65612108, 0.01736321,
    -2.16597676, 1.78554118, -0.04725154,
    0.10155818, -0.12943749, 1.03004253);

vec4 hook() {
    vec4 color = HOOKED_texOff(0);
    vec3 ipt = color.rgb - vec3(0.0, 0.5004888, 0.5004888);
    vec3 lms = pq_to_linear(ipt_to_lms * ipt);
    vec3 rgb = linear_to_pq(lms_to_bt2020 * (uncrosstalk * lms));
    float y = dot(rgb, vec3(0.2627, 0.6780, 0.0593));
    color.rgb = vec3(y, (rgb.b - y) / 1.8814 + 0.5004888, (rgb.r - y) / 1.4746 + 0.5004888);
    return color;
}
