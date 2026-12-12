#version 330
in vec2 uv;
out vec4 pixel;
uniform sampler2D stage;
uniform vec2 focus;
uniform float bloom;
uniform float fade;
uniform float seed;
float noise(vec2 co) {
    return fract(52.982*fract(dot(co,vec2(.06711056,.00583715))+seed));
}
void main(){
    vec4 tap=textureLod(stage,uv,0.);
    float coc=abs(tap.w-focus.x)*focus.y;
    vec3 c=tap.rgb;
    if(coc>.28){
        float mip=clamp(log2(1.+coc),0.,5.);
        c=textureLod(stage,uv,mip).rgb;
    }
    vec3 glow=textureLod(stage,uv,4.).rgb*.6+textureLod(stage,uv,6.).rgb*.4;
    c+=bloom*max(vec3(0.),glow-.3);
    c=mix(c,1.-.21*exp(-max(c-.79,0.)/.21),step(.79,c));
    c=c*fade+(noise(gl_FragCoord.xy)-.5)*.009;
    pixel=vec4(c,1.);
}
