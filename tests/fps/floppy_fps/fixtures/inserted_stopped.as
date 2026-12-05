; Keep DF0 selected with disk DMA disabled.
    move.w #$2700,sr
    move.l #$7f000,sp
    bsr.s initialize
    move.b #$f7,CIAB_PRB
    move.w #$4654,MARKER
idle:
    bra.s idle

    include "common.i"
