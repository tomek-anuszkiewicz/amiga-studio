; Keep DF0 selected with disk DMA disabled. The host ejects after READY.
    move.w #$2700,sr
    move.l #$7f000,sp
    bsr.s initialize
    move.b #$7f,CIAB_PRB
    move.b #$77,CIAB_PRB
    move.w #$4656,MARKER
idle:
    bra.s idle

    include "common.i"
