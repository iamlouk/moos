-- An Integer literal keeps its sign through `--format`: `+0` must not become
-- `0`, which re-parses as a Natural and changes the type (`0` : Natural is not
-- `+0` : Integer). Also checks that Natural and negative literals are untouched
-- and that formatting is idempotent and type-preserving.
-- RUN: %dhall --format < %s | %dhall --format | FileCheck %s
-- RUN: %dhall --check < %s | FileCheck --check-prefix=TYPE %s
-- RUN: %dhall --format < %s | %dhall --check | FileCheck --check-prefix=TYPE %s
let
  zero = +0
let
  pos = +42
let
  neg = -42
let
  nat = 0
in
  { zero = zero, pos = pos, neg = neg, nat = nat }

-- CHECK: let zero = +0 in let pos = +42 in let neg = -42 in let nat = 0 in
-- CHECK: { nat = nat, neg = neg, pos = pos, zero = zero }
-- TYPE: { nat : Natural, neg : Integer, pos : Integer, zero : Integer }
