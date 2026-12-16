-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalToIntegerOneA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\+1}}
