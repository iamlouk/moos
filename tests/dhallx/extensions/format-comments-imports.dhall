-- Comments around import alternatives, `if`/`then`/`else` and multi-line text
-- literals stay where they were written (a `--` inside a `''...''` literal is
-- text, not a comment). Nothing here is evaluated: the imports are missing on
-- purpose, so this only checks the layout and idempotence.
-- RUN: %dhall --format < %s | %dhall --format | FileCheck %s
{- a block comment
   spanning two lines -}
let
  alt =
    -- the fallback chain
    ./missing.dhall ? ./also-missing.dhall -- after the chain
let
  pick =
    if 1 == 1 -- the guard
    then 1 -- the then branch
    else 2
let
  txt = ''
    -- this is text, not a comment
    second line -- nor is this
    ''
in
  { alt = alt
  , pick = pick
  , txt = txt
  }
-- CHECK: {- a block comment
-- CHECK-NEXT: spanning two lines -}
-- CHECK-NEXT: let alt =
-- CHECK-NEXT: -- the fallback chain
-- CHECK-NEXT: ./missing.dhall ? ./also-missing.dhall
-- CHECK-NEXT: -- after the chain
-- CHECK-NEXT: let pick =
-- CHECK-NEXT: if 1 == 1
-- CHECK-NEXT: -- the guard
-- CHECK-NEXT: then 1
-- CHECK-NEXT: -- the then branch
-- CHECK-NEXT: else 2
-- CHECK-NEXT: let txt = "-- this is text, not a comment\nsecond line -- nor is this\n"
-- CHECK-NEXT: in { alt = alt, pick = pick, txt = txt }
