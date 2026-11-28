/* Read pixels off the X screen in a tight loop: grab <ms> x1 y1 x2 y2 ... */
#include <X11/Xlib.h>
#include <X11/Xutil.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>
static long now_ms(void){struct timespec t;clock_gettime(CLOCK_MONOTONIC,&t);return t.tv_sec*1000+t.tv_nsec/1000000;}
int main(int argc,char**argv){
  Display*d=XOpenDisplay(NULL); if(!d) return 1;
  Window root=DefaultRootWindow(d); long dur=atol(argv[1]); int n=(argc-2)/2;
  long start=now_ms();
  while(now_ms()-start<dur){
    printf("%ld",now_ms()-start);
    for(int i=0;i<n;i++){
      XImage*im=XGetImage(d,root,atoi(argv[2+2*i]),atoi(argv[3+2*i]),1,1,AllPlanes,ZPixmap);
      printf(" #%06lx",im?XGetPixel(im,0,0)&0xffffff:0); if(im) XDestroyImage(im);
    }
    printf("\n");
  }
  return 0;
}
