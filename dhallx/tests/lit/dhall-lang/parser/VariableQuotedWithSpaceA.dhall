-- RUN: %dhall --parse %lang/tests/parser/success/unit/VariableQuotedWithSpaceA.dhall | FileCheck %s

-- CHECK: {{ x }}
