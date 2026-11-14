-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/List/concatMap/0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{List Natural}}
