-- Comments stay attached to the node they were written next to instead of
-- being hoisted to the end of the file; formatting is idempotent and the
-- value is unchanged.
--
-- The CHECK block sits at the END of this file on purpose: `--format` re-emits
-- the comments of its input, so a block at the top would be printed before the
-- expression and could satisfy its own patterns.
-- RUN: %dhall --format < %s | %dhall --format | FileCheck %s
-- RUN: %dhall < %s | FileCheck --check-prefix=VALUE %s
-- RUN: %dhall --format < %s | %dhall | FileCheck --check-prefix=VALUE %s
let
  -- about one
  one = 1
let
  twice = \(n : Natural) -> n * 2 -- inline note
let
  items =
    [ one -- first element
    , twice one {- second element -}
    , 3
    ]
let
  choice = < A : Natural | B >.A -- union constructor
in
  { one = one -- the value of one
  , items = items
  , nested = { inner = one }
  , -- above the text field
    text = ''
      line one
      -- text, not a comment
      line three
      ''
  }
-- CHECK: -- about one
-- CHECK-NEXT: let one = 1
-- CHECK-NEXT: let twice = λ(n : Natural) -> n * 2
-- CHECK-NEXT: -- inline note
-- CHECK-NEXT: let items =
-- CHECK-NEXT: [ one
-- CHECK-NEXT: -- first element
-- CHECK-NEXT: , twice one
-- CHECK-NEXT: {- second element -}
-- CHECK-NEXT: , 3
-- CHECK-NEXT: ]
-- CHECK-NEXT: let choice = <A : Natural | B>.A
-- CHECK-NEXT: -- union constructor
-- CHECK-NEXT: in { one = one
-- CHECK-NEXT: -- the value of one
-- CHECK-NEXT: , items = items
-- CHECK-NEXT: , nested = { inner = one }
-- CHECK-NEXT: -- above the text field
-- CHECK-NEXT: , text = "line one\n-- text, not a comment\nline three\n"
-- CHECK-NEXT: }
-- VALUE: items:
-- VALUE-NEXT: - 1
-- VALUE-NEXT: - 2
-- VALUE-NEXT: - 3
-- VALUE-NEXT: nested:
-- VALUE-NEXT: inner: 1
-- VALUE-NEXT: one: 1
-- VALUE-NEXT: text: |
-- VALUE-NEXT: line one
-- VALUE-NEXT: -- text, not a comment
-- VALUE-NEXT: line three
