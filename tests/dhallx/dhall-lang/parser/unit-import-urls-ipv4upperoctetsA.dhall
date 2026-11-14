-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/urls/ipv4upperoctetsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{https://200\.249\.250\.255/index\.dhall}}
