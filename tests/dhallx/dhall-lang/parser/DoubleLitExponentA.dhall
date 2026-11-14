-- RUN: %dhall --parse %lang/tests/parser/success/unit/DoubleLitExponentA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{12300\.0}}
