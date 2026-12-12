#version 330
in vec2 disc;
flat in vec3 light;
flat in float radius;
out vec4 pixel;
void main(){
    float r=dot(disc,disc);
    if(r>1.) discard;
    vec3 n=vec3(disc,sqrt(1.-r));
    float top=dot(n,vec3(-.28,.52,.81));
    float key=pow(max(0.,top),41.);
    float rim=pow(r,5.);
    vec3 col=light*(.31+.4*n.z+.36*max(top,0.)+1.75*key+rim*.5);
    float d=1./gl_FragCoord.w-radius*n.z;
    gl_FragDepth=1.01-1.01/d;
    pixel=vec4(col,d);
}
