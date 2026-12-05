; Lossless byte RLE. The high bit of a packet header selects repeated or
; literal data. The low seven bits store the length minus one.
; A0 = source, A1 = packet buffer, A2 = restored buffer,
; A3 = source end, A4 = packet buffer start.
; Return restored length in D0, packet length in D1, and checksum in D2.

entry:
    bsr.w encode
    movea.l a1,a5
    movea.l a4,a0
    movea.l a2,a1
    bsr.w decode
    move.l a1,d0
    sub.l a2,d0
    bsr.w checksum
    move.l a5,d1
    sub.l a4,d1
    bra.w finished

encode:
    cmpa.l a3,a0
    beq.s encode_done
    move.b (a0),d0
    moveq #1,d1
    lea 1(a0),a6
find_repeat:
    cmpa.l a3,a6
    beq.s repeat_size_ready
    cmp.b (a6),d0
    bne.s repeat_size_ready
    addq.w #1,d1
    addq.l #1,a6
    cmpi.w #128,d1
    bne.s find_repeat
repeat_size_ready:
    cmpi.w #2,d1
    bcc.s emit_repeat

    ; Continue the literal packet until the next pair or the packet limit.
    movea.l a0,a6
find_literals:
    addq.l #1,a6
    cmpa.l a3,a6
    beq.s emit_literal
    cmpi.w #128,d1
    beq.s emit_literal
    lea 1(a6),a5
    cmpa.l a3,a5
    beq.s add_literal
    move.b (a6),d0
    cmp.b (a5),d0
    beq.s emit_literal
add_literal:
    addq.w #1,d1
    bra.s find_literals

emit_literal:
    move.w d1,d0
    subq.w #1,d0
    move.b d0,(a1)+
    bsr.w copy_bytes
    bra.s encode
emit_repeat:
    subq.w #1,d1
    bset #7,d1
    move.b d1,(a1)+
    move.b d0,(a1)+
    movea.l a6,a0
    bra.s encode
encode_done:
    rts

decode:
    cmpa.l a5,a0
    beq.s decode_done
    moveq #0,d1
    move.b (a0)+,d1
    move.w d1,d0
    andi.w #$7F,d1
    addq.w #1,d1
    btst #7,d0
    bne.s decode_repeat
    bsr.w copy_bytes
    bra.s decode
decode_repeat:
    move.b (a0)+,d0
    subq.w #1,d1
repeat_decoded:
    move.b d0,(a1)+
    dbf d1,repeat_decoded
    bra.s decode
decode_done:
    rts

; Copy D1 bytes from A0 to A1. Use wide copies when both addresses
; can reach even alignment together and byte copies otherwise.
copy_bytes:
    move.l a0,d2
    move.l a1,d3
    eor.l d2,d3
    btst #0,d3
    bne.s copy_tail
    btst #0,d2
    beq.s copy_long
    move.b (a0)+,(a1)+
    subq.w #1,d1
copy_long:
    cmpi.w #4,d1
    bcs.s copy_word
    move.l (a0)+,(a1)+
    subq.w #4,d1
    bra.s copy_long
copy_word:
    btst #1,d1
    beq.s copy_tail
    move.w (a0)+,(a1)+
    subq.w #2,d1
copy_tail:
    subq.w #1,d1
    bcs.s copy_done
copy_byte:
    move.b (a0)+,(a1)+
    dbf d1,copy_byte
copy_done:
    rts

; Return the Fletcher-16 checksum in D2. Reducing the second sum at
; the end is equivalent to reducing it after every byte.
checksum:
    movea.l a2,a6
    move.w d0,d5
    subq.w #1,d5
    moveq #0,d2
    moveq #0,d3
    moveq #0,d4
checksum_next:
    move.b (a6)+,d2
    add.w d2,d3
    cmpi.w #255,d3
    bcs.s checksum_accumulate
    subi.w #255,d3
checksum_accumulate:
    add.l d3,d4
    dbf d5,checksum_next
    divu.w #255,d4
    swap d4
    lsl.w #8,d4
    or.w d3,d4
    moveq #0,d2
    move.w d4,d2
    rts

finished:
    dc.b "M68K_END_MARKER!"
