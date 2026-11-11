-- RUN: %dhall --parse %lang/tests/parser/success/unit/DoubleLitExponentNegativeA.dhall | FileCheck %s

-- CHECK: {{0\.000123}}
