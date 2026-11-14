-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Natural/product/0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Natural}}
