-- RUN: %dhall --check %lang/tests/type-inference/success/unit/AssertSimpleA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{2 ≡ 2}}
