-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/pathTerminationUnionA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{<foo : \./example \| bar : \./example>}}
