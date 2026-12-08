; Disk Patrol. ROM entry at $FC0100, with prepared ADF in DF0.
; Sector 0 supplies the colors for the 16 by 10 board. This guest reads the
; magnetic stream with Amiga disk DMA. It has no filesystem or host call.
CUSTOM      equ $dff000
CIAA_PRA    equ $bfe001
CIAA_DDRA   equ $bfe201
CIAB_PRB    equ $bfd100
CIAB_DDRB   equ $bfd300
CIAB_ICR    equ $bfdd00
DISK_RAW    equ $5000
SECTOR      equ $5500
COPPER      equ $6000
SHIP        equ $6100
SHOT        equ $6140
SPR_OFF     equ $6150
PLANE_A     equ $10000
PLANE_B     equ $12800
ROW_BYTES   equ 40

entry:
    move.w #$2700,sr
    lea CUSTOM,a6
    move.w #$7fff,$096(a6)
    move.w #$7fff,$09a(a6)
    move.w #$7fff,$09c(a6)
    move.w #$0100,$100(a6)
    move.w #$019e,$180(a6)

    ; Release overlay, turn on the motor and select head 0 of DF0.
    move.b #$fe,CIAA_PRA
    move.b #$01,CIAA_DDRA
    move.b #$ff,CIAB_PRB
    move.b #$ff,CIAB_DDRB
    move.b #$7f,CIAB_PRB
    move.b #$77,CIAB_PRB
wait_ready:
    btst #5,CIAA_PRA
    bne.s wait_ready

    ; Synchronize after index. Transfer the first sector and one spare word,
    ; because disk DMA can finish before the requested last word reaches RAM.
    move.w #0,$024(a6)
    move.l #DISK_RAW,$020(a6)
    move.w #$4489,$07e(a6)
    move.w #$8500,$09e(a6)
    move.w #$8210,$096(a6)
    move.b CIAB_ICR,d0
wait_index:
    btst #4,CIAB_ICR
    beq.s wait_index
    move.w #$1002,$09c(a6)
    move.w #$821e,$024(a6)
    move.w #$821e,$024(a6)
wait_dma:
    move.w $01e(a6),d0
    btst #1,d0
    beq.s wait_dma

    ; Paula may have synchronized on the first or the second sync word.
    lea DISK_RAW+56,a0
    cmpi.w #$4489,DISK_RAW
    bne.s sector_data
    addq.l #2,a0
sector_data:
    lea 512(a0),a1
    lea SECTOR,a2
    move.l #$55555555,d2
    moveq #127,d3
decode_sector:
    move.l (a0)+,d0
    move.l (a1)+,d1
    and.l d2,d0
    and.l d2,d1
    add.l d0,d0
    or.l d1,d0
    move.l d0,(a2)+
    dbra d3,decode_sector
    move.w #$0010,$096(a6)
    move.b #$7f,CIAB_PRB
    move.b #$f7,CIAB_PRB
    move.b #$ff,CIAB_PRB

    ; Clear both bitplanes, then paint 16-pixel tiles from the sector's
    ; low two bits. The top and side borders stay in the background color.
    lea PLANE_A,a0
    lea PLANE_B,a1
    move.w #2559,d0
clear_screen:
    clr.l (a0)+
    clr.l (a1)+
    dbra d0,clear_screen
    lea PLANE_A+24*ROW_BYTES+4,a0
    lea PLANE_B+24*ROW_BYTES+4,a1
    lea SECTOR,a2
    moveq #9,d7
tile_row:
    moveq #15,d6
tile:
    moveq #0,d1
    moveq #0,d2
    move.b (a2)+,d0
    btst #0,d0
    beq.s plane_b
    move.w #$7ffe,d1
plane_b:
    btst #1,d0
    beq.s tile_scanlines
    move.w #$7ffe,d2
tile_scanlines:
    movea.l a0,a3
    movea.l a1,a4
    moveq #14,d5
tile_scanline:
    move.w d1,(a3)
    move.w d2,(a4)
    lea ROW_BYTES(a3),a3
    lea ROW_BYTES(a4),a4
    dbra d5,tile_scanline
    addq.l #2,a0
    addq.l #2,a1
    dbra d6,tile
    lea 16*ROW_BYTES-32(a0),a0
    lea 16*ROW_BYTES-32(a1),a1
    dbra d7,tile_row

    lea copper_data(pc),a0
    lea COPPER,a1
    moveq #((copper_end-copper_data)/4)-1,d0
copy_copper:
    move.l (a0)+,(a1)+
    dbra d0,copy_copper

    lea SHIP,a0
    clr.l (a0)+
    lea ship_art(pc),a1
    moveq #11,d0
copy_ship:
    move.l (a1)+,(a0)+
    dbra d0,copy_ship
    clr.l (a0)
    lea SHOT,a0
    clr.l (a0)+
    move.l #$01800180,(a0)+
    move.l #$03c003c0,(a0)+
    clr.l (a0)
    clr.l SPR_OFF

    ; PAL lores, 320×224. Copper reloads the plane and sprite streams
    ; at the start of each field.
    move.w #$3881,$08e(a6)
    move.w #$18c1,$090(a6)
    move.w #$0038,$092(a6)
    move.w #$00d0,$094(a6)
    move.w #$2200,$100(a6)
    clr.w $102(a6)
    move.w #$003f,$104(a6)
    clr.w $108(a6)
    clr.w $10a(a6)
    move.w #$0248,$182(a6)
    move.w #$036a,$184(a6)
    move.w #$047c,$186(a6)
    move.w #$0fc5,$1a2(a6)
    move.w #$0d63,$1a4(a6)
    move.w #$0ffd,$1a6(a6)
    move.l #COPPER,$080(a6)

    move.w #$0114,d4          ; Ship and shot coordinates in hardware pixels.
    move.w #$00b0,d5
    moveq #0,d6               ; Zero means there is no shot in flight.
    moveq #0,d7               ; Animation phase.
    move.w #$83a0,$096(a6)

wait_frame:
    ; Start input and sprite updates on line 300, before Copper reloads
    ; the streams in the next field. VPOSR bit 0 is the high line bit.
    move.l $004(a6),d0
    andi.l #$0001ff00,d0
    cmpi.l #$00012c00,d0
    bne.s wait_frame
    move.w $00c(a6),d0
    move.w d0,d1
    lsr.w #1,d1
    eor.w d0,d1               ; XOR adjacent bits to recover Up and Down.

    btst #9,d0
    beq.s right
    cmpi.w #$0090,d4
    bls.s right
    subq.w #2,d4
right:
    btst #1,d0
    beq.s up
    cmpi.w #$01a0,d4
    bhs.s up
    addq.w #2,d4
up:
    btst #8,d1
    beq.s down
    cmpi.w #$0043,d5
    bls.s down
    subq.w #2,d5
down:
    btst #0,d1
    beq.s ship_position
    cmpi.w #$00eb,d5
    bhs.s ship_position
    addq.w #2,d5
ship_position:
    lea SHIP,a0
    move.w d4,d0
    move.w d5,d1
    moveq #12,d2
    bsr sprite_position

    tst.w d6
    beq.s fire
    subq.w #4,d6
    cmpi.w #$003b,d6
    bhs.s shot_position
    moveq #0,d6
fire:
    btst #7,CIAA_PRA
    bne.s shot_position
    move.w d4,d3
    move.w d5,d6
    subq.w #4,d6
shot_position:
    lea SHOT,a0
    tst.w d6
    beq.s hide_shot
    move.w d3,d0
    move.w d6,d1
    moveq #2,d2
    bsr sprite_position
    bra.s animate
hide_shot:
    clr.l (a0)

animate:
    addq.w #1,d7
    move.w d7,d0
    lsr.w #1,d0
    andi.w #$0006,d0
    lea exhaust(pc),a0
    move.w (a0,d0.w),SHIP+44
    move.w (a0,d0.w),SHIP+48
wait_field_start:
    ; COLOR00 also colors the border. Update it on line zero, before
    ; the first visible line of the new field.
    move.l $004(a6),d0
    andi.l #$0001ff00,d0
    bne.s wait_field_start
    move.w d7,d0
    lsr.w #2,d0
    andi.w #$000e,d0
    lea background(pc),a0
    move.w (a0,d0.w),$180(a6)
    bra wait_frame

; A0 is a sprite header, D0 horizontal position, D1 start line and D2
; height. The ship and projectile stay below line 256.
sprite_position:
    move.w d0,-(sp)
    lsr.w #1,d0
    andi.w #$00ff,d0
    lsl.w #8,d1
    or.w d1,d0
    move.w d0,(a0)+
    move.w (sp)+,d0
    andi.w #1,d0
    lsl.w #8,d2
    add.w d2,d1
    or.w d1,d0
    move.w d0,(a0)
    rts

copper_data:
    dc.w $00e0,$0001,$00e2,$0000,$00e4,$0001,$00e6,$2800
    dc.w $0120,$0000,$0122,SHIP,$0124,$0000,$0126,SHOT
    dc.w $0128,$0000,$012a,SPR_OFF,$012c,$0000,$012e,SPR_OFF
    dc.w $0130,$0000,$0132,SPR_OFF,$0134,$0000,$0136,SPR_OFF
    dc.w $0138,$0000,$013a,SPR_OFF,$013c,$0000,$013e,SPR_OFF
    dc.w $ffff,$fffe
copper_end:
ship_art:
    dc.l $01800180,$03c003c0,$07e007e0,$0ff007e0
    dc.l $1ff80e70,$3ffc1c38,$7ffe1818,$ffff03c0
    dc.l $e0070180,$c0030000,$04200420,$01800180
background:
    dc.w $0124,$0125,$0137,$0148,$0149,$0148,$0137,$0125
exhaust:
    dc.w $0240,$03c0,$0180,$0000
