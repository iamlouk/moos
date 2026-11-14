-- RUN: %dhall --parse %lang/tests/parser/success/unit/VariableQuotedWithSpaceA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{ x }}
