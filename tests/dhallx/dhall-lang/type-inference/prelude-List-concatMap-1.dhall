-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/List/concatMap/1A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{List Natural}}
