#version 330
in vec3 spectrum;
in float side;
out vec4 pixel;
void main(){
    pixel=vec4(spectrum*(1.-side*side),0.);
}
