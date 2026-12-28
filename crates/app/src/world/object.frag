in vec3 way;
in vec3 up;
in vec2 at;
in vec4 mark;

uniform sampler2D picture;
uniform highp sampler2DArray grounds;
uniform int layer;
uniform vec3 base;
uniform bool cutout;
uniform bool wall;
uniform vec3 eye;

out vec4 color;

void main() {
    vec4 own = texture(picture, at);
    if (wall) {
        vec3 p = (way + eye) * 0.05;
        vec3 dx = dFdx(p);
        vec3 dy = dFdy(p);
        vec3 n = normalize(up);
        vec3 sides = weights(n);
        // 114 ist der schlichte steinboden
        vec3 rock = around(grounds, float(layer), p, sides, dx, dy);
        vec3 flat_rock = around(grounds, 114.0, p, sides, dx, dy);
        own.rgb = mix(rock, flat_rock, smoothstep(0.5, 0.8, n.y));
    } else if (layer >= 0) {
        own = texture(grounds, vec3(at, float(layer)));
    }
    if (cutout && own.a < 0.4) {
        discard;
    }
    vec3 lit = light(own.rgb * base, normalize(up), way);
    color = vec4(mix(lit, mark.rgb, mark.a), 1.0);
}
