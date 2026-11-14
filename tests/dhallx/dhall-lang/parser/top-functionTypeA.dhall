-- RUN: %dhall --parse %lang/tests/parser/success/functionTypeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool -> Bool -> Bool}}
