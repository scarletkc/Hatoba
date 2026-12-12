#version 330
in vec2 uv;
uniform vec4 area;
uniform sampler2D glyph;
uniform vec3 ink;
uniform bool colorImage;
uniform vec3 endInk;
uniform vec3 effect;
out vec4 pixel;
void main(){
    vec2 q=((uv-.5)*vec2(16.,9.)-area.xy)*vec2(1,-1)/area.zw+.5;
    if(min(q.x,q.y)<0.||max(q.x,q.y)>1.) discard;
    vec4 source=texture(glyph,q,effect.z);
    if(colorImage) {
        pixel=vec4(source.rgb,source.a*effect.x);
        return;
    }
    float a=source.r*effect.x;
    a*=1.-smoothstep(effect.y,effect.y+.012,q.x);
    pixel=vec4(mix(ink,endInk,q.x*.3+q.y*.7),a);
}
