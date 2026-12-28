in vec3 way;
in vec3 up;
in vec2 at;
in vec3 place;
in float gone;

uniform highp usampler2D paint;
uniform highp sampler2DArray grounds;
uniform float repeat[128];
uniform bool water;
uniform vec4 quarters;

out vec4 color;

vec3 picture(uint layer, vec3 sides, vec3 dx, vec3 dy) {
    float times = repeat[layer];
    return around(grounds, float(layer), place * times, sides, dx * times, dy * times);
}

vec3 ground(ivec2 cell, vec3 sides, vec3 dx, vec3 dy) {
    uvec4 p = texelFetch(paint, clamp(cell, ivec2(0), ivec2(259)), 0);
    vec3 first = p.b < 255u ? picture(p.r & 127u, sides, dx, dy) : vec3(0.0);
    vec3 second = p.b > 0u ? picture(p.g & 127u, sides, dx, dy) : vec3(0.0);
    return mix(first, second, float(p.b) / 255.0);
}

void main() {
    vec3 n = normalize(up);
    if (water) {
        // den rest zeichnet schon eine feinere kachel
        int quarter = (at.x < 128.0 ? 0 : 1) + (at.y < 128.0 ? 0 : 2);
        if (quarters[quarter] < 0.5) {
            discard;
        }
        color = vec4(light(vec3(0.16, 0.42, 0.55), n, way), 0.72);
        return;
    }
    vec3 dx = dFdx(place);
    vec3 dy = dFdy(place);
    // da ist ein loch, was man dort sieht, steckt im netz vom untergrund
    if (gone != 0.0) {
        discard;
    }
    vec3 sides = weights(n);
    vec2 texel = at + 2.0;
    ivec2 cell = ivec2(floor(texel));
    vec2 f = fract(texel);
    vec3 top = mix(ground(cell, sides, dx, dy), ground(cell + ivec2(1, 0), sides, dx, dy), f.x);
    vec3 bottom = mix(ground(cell + ivec2(0, 1), sides, dx, dy), ground(cell + ivec2(1, 1), sides, dx, dy), f.x);
    color = vec4(light(mix(top, bottom, f.y), n, way), 1.0);
}
