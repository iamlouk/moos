-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/ImportAsNoSpaceA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\./import asText}}
