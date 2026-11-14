-- RUN: %dhall --check %lang/tests/type-inference/success/unit/AssertTrivialA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{1 ≡ 1}}
