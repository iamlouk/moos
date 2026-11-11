-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalToIntegerOneA.dhall | FileCheck %s

-- CHECK: {{1}}
