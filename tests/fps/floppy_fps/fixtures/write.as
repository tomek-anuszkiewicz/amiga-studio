; Write the last sector on the upper surface. Align to INDEX and start within
; its old data, so the new sector fits before the next INDEX and leaves its
; neighbor intact. Allow a pause while waiting for INDEX and during the first timer interval.
SCRATCH_HEADER  equ $ff010a01
TIMER_TICKS     equ 63000      ; Two E-clock intervals of ~89 ms each.
WRITE_WORDS     equ 544+2      ; A sector plus a tail for the disk serializer.

    move.w #$2700,sr
    move.l #$7f000,sp
    bsr.w initialize
    bsr.w show_picture
    move.w #$4652,MARKER
    bsr.w start_drive
wait_writable:
    btst #3,CIAA_PRA
    beq.s wait_writable
    move.b #$7f,CIAB_ICR       ; Mask interrupts. Poll FLAG and Timer A.
    move.b #0,CIAB_CRA
    move.w #$0400,$09e(a6)     ; Disable WORDSYNC for writes.
    move.w #$8100,$09e(a6)     ; Fast disk cells.
    move.w #$8010,$096(a6)

next_write:
    lea SECTOR_BUFFER,a0
    moveq #0,d0
    move.w #511,d2
fill_sector:
    move.b d0,d1
    eori.b #$a5,d1
    move.b d1,(a0)+
    addq.w #1,d0
    dbra d2,fill_sector
    lea SECTOR_BUFFER,a0
    lea expected_write(pc),a1
    bsr.w compare_sector
    bne.w guest_fault
    bsr.w encode_sector
    move.b CIAB_ICR,d0
    move.w #1,WRITE_IDLE
await_index:
    move.b CIAB_ICR,d0
    btst #4,d0
    beq.s await_index
    bsr.w wait_timer
    clr.w WRITE_IDLE
    bsr.w wait_timer
    btst #3,CIAA_PRA
    beq.w guest_fault
    move.w #$1002,$09c(a6)
    move.l #RAW_BUFFER,$020(a6)
    move.w #$c000+WRITE_WORDS,$024(a6)
    move.w #$c000+WRITE_WORDS,$024(a6)
await_block:
    move.w $01e(a6),d0
    btst #1,d0
    beq.s await_block
    ; Paula still serializes its queued tail after signaling block completion.
    addq.w #1,TRANSFERS
    bra.w next_write

wait_timer:
    move.b #TIMER_TICKS&255,CIAB_TALO
    move.b #TIMER_TICKS>>8,CIAB_TAHI
    move.b #$19,CIAB_CRA
await_timer:
    move.b CIAB_ICR,d0
    btst #0,d0
    beq.s await_timer
    rts

encode_sector:
    move.l #$55555555,d7
    lea RAW_BUFFER,a0
    move.l #$aaaaaaaa,(a0)+
    move.l #$44894489,(a0)+
    move.l #SCRATCH_HEADER,d0
    bsr.w split_word
    move.l d1,(a0)+
    move.l d0,(a0)+
    eor.l d1,d0
    moveq #7,d2
clear_label:
    clr.l (a0)+
    dbra d2,clear_label
    bsr.w split_word
    move.l d1,(a0)+
    move.l d0,(a0)+
    lea 8(a0),a1
    lea 512(a1),a2
    lea SECTOR_BUFFER,a3
    moveq #0,d3
    moveq #127,d2
encode_word:
    move.l (a3)+,d0
    bsr.w split_word
    move.l d1,(a1)+
    move.l d0,(a2)+
    eor.l d0,d3
    eor.l d1,d3
    dbra d2,encode_word
    move.l d3,d0
    bsr.w split_word
    move.l d1,(a0)+
    move.l d0,(a0)
    lea RAW_BUFFER+8,a0
    move.l #$80000000,d3       ; The preceding sync word ends in a one.
    move.w #269,d2            ; 1080 body bytes.
apply_clocks:
    move.l (a0),d0
    move.l d0,d1
    lsl.l #1,d1
    move.l d0,d4
    lsr.l #1,d4
    or.l d4,d1
    or.l d3,d1
    not.l d1
    andi.l #$aaaaaaaa,d1
    or.l d0,d1
    move.l d1,(a0)+
    andi.l #1,d0
    ror.l #1,d0
    move.l d0,d3
    dbra d2,apply_clocks
    move.l #$aaaaaaaa,d0
    not.l d3
    and.l d3,d0
    move.l d0,(a0)
    rts
split_word:
    move.l d0,d1
    lsr.l #1,d1
    and.l d7,d1
    and.l d7,d0
    rts

    include "common.i"
    include "transfer.i"
expected_write:
    incbin "write.sector"
