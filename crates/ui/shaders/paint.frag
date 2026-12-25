// One shader for everything, so a frame is one draw call.
// v_params: x = corner radius, y = edge softness (0 = antialiased edge), z = kind
//   kind 0: rounded rectangle   kind 1: text glyph   kind 2: image, clipped to the rectangle
//   kind 3: the outline of a rounded rectangle, v_uv.x wide (inside the edge)
//   kind 4: the picture texture (one screenshot), clipped to the rectangle
uniform sampler2D u_glyphs;
uniform sampler2D u_images;
uniform sampler2D u_pictures;
uniform float u_aa;
varying vec2 v_uv;
varying vec4 v_color;
varying vec2 v_local;
varying vec2 v_half;
varying vec3 v_params;

void main() {
    float r = v_params.x;
    float soft = max(v_params.y, u_aa);
    vec2 q = abs(v_local) - v_half + vec2(r);
    // Scaled down to be squared: on a TV's 16-bit floats 256 squared is infinite.
    float d = length(max(q, 0.0) * 0.0625) * 16.0 + min(max(q.x, q.y), 0.0) - r;
    float cover = clamp(0.5 - d / soft, 0.0, 1.0);
    vec4 c = vec4(v_color.rgb * v_color.a, v_color.a);
    if (v_params.z > 3.5) {
        gl_FragColor = texture2D(u_pictures, v_uv) * (v_color.a * cover);
    } else if (v_params.z > 2.5) {
        float inner = clamp(0.5 + (d + v_uv.x) / soft, 0.0, 1.0);
        gl_FragColor = c * cover * inner;
    } else if (v_params.z > 1.5) {
        gl_FragColor = texture2D(u_images, v_uv) * (v_color.a * cover);
    } else if (v_params.z > 0.5) {
        gl_FragColor = c * texture2D(u_glyphs, v_uv).a;
    } else {
        gl_FragColor = c * cover;
    }
}
