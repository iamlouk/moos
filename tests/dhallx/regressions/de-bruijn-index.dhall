-- Regression: de Bruijn index syntax `x@n` must parse and evaluate.
--
-- `85ffd7a` added a trailing-input check to the parser, which turned the
-- long-standing "`@n` is silently dropped" leniency into a hard parse error:
-- `x@0` stopped parsing at all. `@n` is now implemented, so the index has to
-- survive substitution too — a same-name binder crossed on the way to the
-- occurrence hides index 0 but not the outer indices `x@n` still reaches.
--
-- RUN: %dhall --normalize < %s | FileCheck %s
-- CHECK: { a = 1, b = 2, c = 30, d = 10, e = 1, f = 3, g = 1, h = 1, i = 1 }
let x = 1

let x = 2

in  { a = x@1
    , b = x@0
    -- ASCII lambda: the outer `x` is index 1 inside the inner binder
    , c = (\(x : Natural) -> \(x : Natural) -> x@1 + x@0) 10 20
    , d = (\(x : Natural) -> \(x : Natural) -> x@1) 10 20
    -- Unicode lambda, the form `parser/success/identifierA.dhall` uses
    , e = (let x = 1 in λ(x : Natural) → x@1) 5
    , f = let x = 1 let y = 2 in x@0 + y@0
    -- `_` is an ordinary name, so `_@n` indexes it like any other
    , g = (let _ = 1 in λ(_ : Natural) → _@1) 5
    , h = let _ = 1 let _ = 2 in _@1
    , i = (\(_ : Natural) -> \(_ : Natural) -> \(_ : Natural) -> _@2) 1 2 3
    }
