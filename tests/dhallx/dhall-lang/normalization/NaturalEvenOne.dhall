-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalEvenOneA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{False}}
