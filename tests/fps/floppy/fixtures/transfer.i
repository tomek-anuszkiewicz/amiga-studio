; The caller supplies decoded or outgoing bytes in A0 and expected bytes in A1.
; Compare all 512 bytes, using the same loop and instruction count on a mismatch.
compare_sector:
    move.w #511,d2
    moveq #0,d5
compare_byte:
    move.b (a0)+,d0
    move.b (a1)+,d1
    eor.b d1,d0
    or.b d0,d5
    dbra d2,compare_byte
    tst.b d5
    rts

; Both transfer workloads unpack and display the same four-plane image.
; A nonzero count encodes a repeat. Bit 7 means the run contains literal bytes.
show_picture:
    lea picture(pc),a0
    lea PLANES,a1
picture_next_run:
    moveq #0,d0
    move.b (a0)+,d0
    beq.s picture_complete
    bmi.s picture_literal
    subq.w #1,d0
    move.b (a0)+,d1
picture_fill:
    move.b d1,(a1)+
    dbra d0,picture_fill
    bra.s picture_next_run
picture_literal:
    andi.w #127,d0
    subq.w #1,d0
picture_copy:
    move.b (a0)+,(a1)+
    dbra d0,picture_copy
    bra.s picture_next_run
picture_complete:
    ; Undo the XOR against the preceding 40-byte row.
    lea PLANES,a0
    lea PLANES+40,a1
    move.w #4*PLANE_BYTES-40-1,d0
picture_restore:
    move.b (a0)+,d1
    eor.b d1,(a1)+
    dbra d0,picture_restore
    lea display_list(pc),a0
    lea COPPER,a1
    move.w #(display_end-display_list)/4-1,d0
copy_copper:
    move.l (a0)+,(a1)+
    dbra d0,copy_copper
    move.l #COPPER,$080(a6)
    clr.w $088(a6)
    move.w #$8380,$096(a6)
    rts

start_drive:
    move.b #$7b,CIAB_PRB        ; MOTOR on, lower-to-upper side change, all deselected.
    move.b #$73,CIAB_PRB        ; Select DF0 on the upper surface of cylinder zero.
wait_ready:
    btst #5,CIAA_PRA
    bne.s wait_ready
    rts

display_list:
    dc.w $08e,$2c81,$090,$2cc1,$092,$0038,$094,$00d0
    dc.w $100,$4200,$102,0,$108,0,$10a,0
    dc.w $0e0,2,$0e2,0,$0e4,2,$0e6,PLANE_BYTES
    dc.w $0e8,2,$0ea,2*PLANE_BYTES,$0ec,2,$0ee,3*PLANE_BYTES
    dc.w $180,$112,$182,$224,$184,$448,$186,$557
    dc.w $188,$000,$18a,$fff,$18c,$8cf,$18e,$58a
    dc.w $190,$9df,$192,$cef,$194,$79b,$196,$d80
    dc.w $198,$f83,$19a,$fc3,$19c,$135,$19e,$35a
    dc.w $ffff,$fffe
display_end:

picture:
    incbin "picture.rle"
    even
