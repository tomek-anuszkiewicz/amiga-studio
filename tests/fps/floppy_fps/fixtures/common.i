CUSTOM          equ $dff000
CIAA_PRA        equ $bfe001
CIAB_PRB        equ $bfd100
CIAB_DDRB       equ $bfd300
CIAB_ICR        equ $bfdd00
CIAB_TALO       equ $bfd400
CIAB_TAHI       equ $bfd500
CIAB_CRA        equ $bfde00
MARKER          equ $3000
TRANSFERS       equ $3002
FAULT           equ $3004
WRITE_IDLE      equ $3006
RAW_BUFFER      equ $4000
SECTOR_BUFFER   equ $8000
COPPER          equ $10000
PLANES          equ $20000
PLANE_BYTES     equ 320*256/8

; Leave the input lines inactive before making CIA-B port B drive them.
initialize:
    move.w #$2700,sr
    lea CUSTOM,a6
    move.w #$7fff,$096(a6)
    move.w #$7fff,$09a(a6)
    move.w #$7fff,$09c(a6)
    clr.w $024(a6)
    clr.w MARKER
    clr.w TRANSFERS
    clr.w FAULT
    clr.w WRITE_IDLE
    move.b #$ff,CIAB_PRB
    move.b #$ff,CIAB_DDRB
    rts

guest_fault:
    move.w #1,FAULT
    bra.s guest_fault
