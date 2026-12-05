; Alternate fresh DMA reads of two known sectors on the upper surface.
    move.w #$2700,sr
    move.l #$7f000,sp
    bsr.w initialize
    bsr.w show_picture
    move.w #$4651,MARKER
    bsr.w start_drive
    move.w #$4489,$07e(a6)
    move.w #$8500,$09e(a6)     ; WORDSYNC and fast disk cells.
    move.w #$8010,$096(a6)
    moveq #0,d6
next_read:
    move.w #$1002,$09c(a6)
    move.l #RAW_BUFFER,$020(a6)
    ; A revolution plus a full sector includes both candidates at any angle.
    move.w #$9a91,$024(a6)
    move.w #$9a91,$024(a6)
await_block:
    move.w $01e(a6),d0
    btst #1,d0
    beq.s await_block
    clr.w $024(a6)
    move.l #$ff010704,d4
    lea expected_first(pc),a3
    tst.w d6
    beq.s find_sector
    move.l #$ff010803,d4
    lea expected_second(pc),a3
find_sector:
    lea RAW_BUFFER,a0
    move.w #6250,d2
    move.l #$55555555,d7
find_sync:
    ; The first sync word can fall outside a WORDSYNC-started DMA.
    cmpi.w #$4489,(a0)
    bne.s advance
    move.l 2(a0),d0
    move.l 6(a0),d1
    and.l d7,d0
    and.l d7,d1
    lsl.l #1,d0
    or.l d1,d0
    cmp.l d4,d0
    beq.s decode_sector
advance:
    addq.l #2,a0
    dbra d2,find_sync
    bra.w guest_fault
decode_sector:
    lea 58(a0),a1
    lea 570(a0),a2
    lea SECTOR_BUFFER,a0
    moveq #127,d2
decode_word:
    move.l (a1)+,d0
    move.l (a2)+,d1
    and.l d7,d0
    and.l d7,d1
    lsl.l #1,d0
    or.l d1,d0
    move.l d0,(a0)+
    dbra d2,decode_word
    lea SECTOR_BUFFER,a0
    move.l a3,a1
    bsr.w compare_sector
    bne.w guest_fault
    addq.w #1,TRANSFERS
    eori.w #1,d6
    bra.w next_read

    include "common.i"
    include "transfer.i"
expected_first:
    incbin "first.sector"
expected_second:
    incbin "second.sector"
