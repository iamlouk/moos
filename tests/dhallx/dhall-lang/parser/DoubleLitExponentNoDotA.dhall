-- RUN: %dhall --parse %lang/tests/parser/success/unit/DoubleLitExponentNoDotA.dhall | FileCheck %s

-- CHECK: {{10000\.0}}
