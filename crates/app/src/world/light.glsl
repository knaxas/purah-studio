uniform vec3 sky;
uniform float haze;

vec3 light(vec3 own, vec3 up, vec3 way) {
    float sun = max(dot(up, normalize(vec3(0.45, 0.8, 0.35))), 0.0);
    vec3 lit = own * (0.55 + 0.15 * up.y + 0.65 * sun);
    float far = length(way) / haze;
    return mix(lit, sky, 1.0 - exp(-far * far));
}

vec3 weights(vec3 n) {
    vec3 sides = max(abs(n) - 0.35, 0.0);
    return sides / (sides.x + sides.y + sides.z);
}

// von oben und von zwei seiten, sonst ziehen sich steile wände in die länge
vec3 around(highp sampler2DArray all, float layer, vec3 p, vec3 sides, vec3 dx, vec3 dy) {
    vec3 sum = vec3(0.0);
    if (sides.y > 0.0) {
        sum += sides.y * textureGrad(all, vec3(p.xz, layer), dx.xz, dy.xz).rgb;
    }
    if (sides.x > 0.0) {
        sum += sides.x * textureGrad(all, vec3(p.z, -p.y, layer), vec2(dx.z, -dx.y), vec2(dy.z, -dy.y)).rgb;
    }
    if (sides.z > 0.0) {
        sum += sides.z * textureGrad(all, vec3(p.x, -p.y, layer), vec2(dx.x, -dx.y), vec2(dy.x, -dy.y)).rgb;
    }
    return sum;
}
