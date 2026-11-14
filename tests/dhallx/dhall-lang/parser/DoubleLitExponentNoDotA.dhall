-- RUN: %dhall --parse %lang/tests/parser/success/unit/DoubleLitExponentNoDotA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{10000\.0}}
