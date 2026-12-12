"""Render each shot independently so lighting changes only require one new take."""
from pathlib import Path
import sys
import time
import subprocess

from preview import compile_film, Sea, label, still, OUT

FPS=24
W=1920
H=816
CUTS=(0,3.5,8,11.5,14,19.5,21.5,25,28)

def shot_path(index):
    return OUT/f'shot-{index}.mp4'

def shoot(index):
    lib=compile_film()
    sea=Sea()
    text=label()
    start,end=CUTS[index-1:index+1]
    before=time.time()
    dest=shot_path(index)
    cmd=['ffmpeg','-hide_banner','-loglevel','error','-y','-f','rawvideo','-pix_fmt','rgb24',
    '-s',f'{W}x{H}','-r',str(FPS),'-i','-','-vf','scale=out_color_matrix=bt709:out_range=tv,format=yuv420p',
    '-colorspace','bt709','-color_primaries','bt709','-color_trc','bt709','-c:v','libx264','-crf','14','-threads','2',
    '-preset','veryfast',str(dest.with_suffix('.partial.mp4'))]
    with subprocess.Popen(cmd,stdin=subprocess.PIPE) as writer:
        for frame in range(round(start*FPS),round(end*FPS)):
            image=still(lib,sea,text,frame/FPS,W)
            writer.stdin.write(image.tobytes())
            if frame%12==0:
                print(frame/FPS,end,round(time.time()-before,2),flush=True)
    if writer.returncode:
        raise subprocess.CalledProcessError(writer.returncode,cmd)
    dest.with_suffix('.partial.mp4').replace(dest)
    print(dest,round(time.time()-before,2))

if __name__=='__main__':
    for n in sys.argv[1:]:
        shoot(int(n))
