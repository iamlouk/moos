-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/List/reverse/1A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{List Natural}}
