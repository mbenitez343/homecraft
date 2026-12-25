uniform vec2 u_screen;
attribute vec2 a_pos;
attribute vec2 a_uv;
attribute vec4 a_color;
attribute vec2 a_local;
attribute vec2 a_half;
attribute vec3 a_params;
varying vec2 v_uv;
varying vec4 v_color;
varying vec2 v_local;
varying vec2 v_half;
varying vec3 v_params;

void main() {
    v_uv = a_uv;
    v_color = a_color;
    v_local = a_local;
    v_half = a_half;
    v_params = a_params;
    vec2 clip = a_pos / u_screen * 2.0 - 1.0;
    gl_Position = vec4(clip.x, -clip.y, 0.0, 1.0);
}
