#version 330
uniform mat4 model;
uniform sampler2D badge;
uniform float time;
out vec2 disc;
flat out vec3 light;
flat out float radius;

void main() {
    int id=gl_InstanceID;
    vec2 p=(vec2(id%224,id/224)-vec2(111.5,79.5))*.089;
    float n=fract(sin(float(id)*.973)*2930.15);
    float r=length(p);
    float ripple=r*2.24-6.2*time+sin(2.*atan(p.y,p.x)+time)*.44;
    float wave=sin(ripple)*.49+.51*sin(.92*p.x+.54*p.y+2.2*time)+.24*sin(p.x-2.*p.y-time*2.);
    float ignite=1.-smoothstep(.12,.88,abs(r-4.8*time+1.8));
    float settle=smoothstep(1.12,3.16,time+.061*r-.21*n);
    float mark=smoothstep(1.86,3.28,time+.14*p.y);
    vec2 st=.5+p*vec2(1,-1)*.875/5.18;
    vec4 sampleColor=textureLod(badge,clamp(st,0.,1.),3.);
    float activeCell=sampleColor.a;
    float h=wave*1.15+n*.16+ignite*.58;
    float swell=sin(ripple-1.)*.5+.5;
    float z=mix(h, -1.56*(1.-activeCell), settle);
    vec3 world=(model*vec4(p,z,1)).xyz;
    float size=length(model[0].xyz);
    radius=size*mix(.038+.006*n,.052,settle);
    disc=vec2(gl_VertexID%2,gl_VertexID/2)*2.-1.;
    world.xy+=radius*disc;
    float d=24.-world.z;
    gl_Position=vec4(world.x*3.,world.y*(24./4.5),d*1.02-2.02,d);

    vec3 jade=vec3(.072,1.,.58);
    vec3 blue=mix(vec3(.015,.16,1.1),vec3(.52,.98,1.28),pow(swell,3.));
    vec3 field=mix(jade,blue,smoothstep(.06,1.32,time+.07*p.x));
    field+=vec3(.66,.16,.43)*smoothstep(1.,2.,time)*(.5+.5*sin(1.2*p.y+time));
    field*=.065+.27*swell+.34*max(0.,h)+n*n*.49+ignite*.86;
    field+=vec3(.54,.69,.86)*smoothstep(.83,1.46,h+n*.31);
    float peak=exp(-pow(abs(time-2.71+.066*r)*3.8,2.));
    vec3 textureColor=sampleColor.rgb*(1.5+.7*peak);
    light=mix(field,textureColor,mark*activeCell);
    light*=mix(1.,activeCell,smoothstep(2.32,3.19,time+.09*r));
    light+=vec3(.46,.75,1.18)*peak*(.2+.61*n*n);
}
