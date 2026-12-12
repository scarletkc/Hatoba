#version 330
uniform mat4 model;
uniform vec2 size;
in vec3 point;
in vec3 normal;
out vec3 world;
out vec3 pos;
out vec3 norm;
out vec2 uv;
void main() {
    world = (model*vec4(point,1)).xyz;
    float d=24.-world.z;
    gl_Position=vec4(world.x*3.,world.y*(24./4.5),d*1.02-2.02,d);
    pos=point;
    norm=mat3(model)*normal;
    uv=point.xy/size*vec2(1,-1)+.5;
}
