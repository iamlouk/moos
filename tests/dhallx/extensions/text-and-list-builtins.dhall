-- `Text/concat`, `Text/concatSep` and `List/append` are dhallx superset
-- builtins: the reference only has them in the Prelude, so every duild dhall
-- file used to import them. They reduce exactly like the Prelude definitions
-- (`Text/concat` is a `List/fold` of `++`), which is why a mixed list still
-- normalizes to an interpolated string rather than a `++` chain.
-- RUN: %dhall --normalize < %s | FileCheck --match-full-lines %s
-- CHECK: { append = [1, 2, 3], appendEmpty = [] : List Natural, concat = "abc", concatEmpty = "", concatOne = "a", concatSep = "a, b, c", concatSepEmpty = "", concatSepOne = "a", mixed = \x : Text -> "a${x}b", sepMixed = \x : Text -> "${x}, b", single = \x : Text -> x }
let x = "X"

in  { concat = Text/concat [ "a", "b", "c" ]
    , concatEmpty = Text/concat ([] : List Text)
    , concatOne = Text/concat [ "a" ]
    , concatSep = Text/concatSep ", " [ "a", "b", "c" ]
    , concatSepEmpty = Text/concatSep ", " ([] : List Text)
    , concatSepOne = Text/concatSep ", " [ "a" ]
    , append = List/append Natural [ 1, 2 ] [ 3 ]
    , appendEmpty = List/append Natural ([] : List Natural) ([] : List Natural)
    , mixed = \(x : Text) -> Text/concat [ "a", x, "b" ]
    , sepMixed = \(x : Text) -> Text/concatSep ", " [ x, "b" ]
    , single = \(x : Text) -> Text/concat [ x ]
    }
