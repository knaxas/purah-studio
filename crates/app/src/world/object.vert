layout(location = 0) in vec3 point;
layout(location = 1) in vec3 normal;
layout(location = 2) in vec2 place;
layout(location = 3) in vec4 row_x;
layout(location = 4) in vec4 row_y;
layout(location = 5) in vec4 row_z;
layout(location = 6) in vec4 tint;

uniform mat4 view;
uniform bool wall;

out vec3 way;
out vec3 up;
out vec2 at;
out vec4 mark;

void main() {
    vec4 p = vec4(point, 1.0);
    way = vec3(dot(row_x, p), dot(row_y, p), dot(row_z, p));
    up = vec3(dot(row_x.xyz, normal), dot(row_y.xyz, normal), dot(row_z.xyz, normal));
    at = place;
    mark = tint;
    vec3 spot = way;
    if (wall) {
        // liegt fast genau auf dem boden, also schiebe ich es nach hinten, sonst flimmert es
        float down = 3.0 * smoothstep(0.4, 0.8, normal.y);
        spot *= 1.0 + min(down / max(abs(way.y), 0.1), 0.1);
    }
    gl_Position = view * vec4(spot, 1.0);
}
