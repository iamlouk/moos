-- Regression: `[] : List K` behind a let binding keeps its annotation through
-- normalization (EmptyList stores the full `List T` type)
-- RUN: %dhall --check < %s | FileCheck %s
-- CHECK: List { a : Text }
let K = { a : Text } in [] : List K
