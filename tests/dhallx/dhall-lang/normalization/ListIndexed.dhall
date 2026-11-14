-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListIndexedA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{List/indexed}}
