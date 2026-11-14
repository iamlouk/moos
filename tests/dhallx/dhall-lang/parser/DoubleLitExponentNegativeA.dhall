-- RUN: %dhall --parse %lang/tests/parser/success/unit/DoubleLitExponentNegativeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{0\.000123}}
