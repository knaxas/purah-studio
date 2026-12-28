layout(location = 0) in vec2 point;
layout(location = 1) in float height;
layout(location = 2) in vec4 normal;

uniform mat4 view;
uniform vec3 eye;
uniform vec3 corner;

out vec3 way;
out vec3 up;
out vec2 at;
out vec3 place;
out float gone;

void main() {
    // corner.z ist die größe
    vec2 spot = corner.xy + point / 256.0 * corner.z;
    place = vec3(spot.x, height, spot.y);
    way = vec3(corner.x - eye.x + point.x / 256.0 * corner.z, height - eye.y,
               corner.y - eye.z + point.y / 256.0 * corner.z);
    up = normal.xyz;
    gone = normal.w;
    at = point;
    gl_Position = view * vec4(way, 1.0);
}
