-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/List/length/0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Natural}}
