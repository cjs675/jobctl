"""Optional interoperability check. Run after building the debug binary."""
import asyncio
import subprocess
import tempfile
from pathlib import Path

from mcp import ClientSession, StdioServerParameters
from mcp.client.stdio import stdio_client


async def main():
    binary = Path(__file__).resolve().parents[1] / "target/debug/jobctl"
    with tempfile.TemporaryDirectory() as home:
        cli = [str(binary), "--home", home]
        try:
            subprocess.run([*cli, "assign", "demo", "peer", "Smoke"], check=True)
            params = StdioServerParameters(
                command=str(binary), args=["--home", home, "--as", "peer", "mcp"]
            )
            async with stdio_client(params) as streams, ClientSession(*streams) as client:
                await client.initialize()
                tools = await client.list_tools()
                assert len(tools.tools) == 7
                for name, args in [
                    ("board", {"project": "demo"}),
                    ("inspect", {"task": 1}),
                    ("history", {"task": 1}),
                    ("read", {"event": 1}),
                    ("inbox", {}),
                    ("stats", {"week": True, "by": "project"}),
                    ("events", {"after": 0}),
                ]:
                    result = await client.call_tool("jobctl_" + name, args)
                    assert not result.isError, result
                    data = result.structuredContent["data"]
                    if name == "events":
                        assert data[0]["kind"] == "task.assigned"
                    if name == "inbox":
                        assert data[0]["title"] == "Smoke" and data[0]["kind"] == "assigned"
                    print(name, "OK")
        finally:
            subprocess.run([*cli, "daemon", "stop"], check=True)


asyncio.run(main())
