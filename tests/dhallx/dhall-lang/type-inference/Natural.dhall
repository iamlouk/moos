-- RUN: %dhall --check %lang/tests/type-inference/success/unit/NaturalA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Type}}
