-- RUN: %dhall --parse %lang/tests/parser/success/unit/ForallUnderscoreA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{T -> x}}
