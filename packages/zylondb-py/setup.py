import os
from pathlib import Path
from setuptools import setup
from wheel.bdist_wheel import bdist_wheel as _bdist_wheel


class ZylonBdistWheel(_bdist_wheel):
    """Tag wheel with platform when native zylon_ffi shared library is bundled."""

    def finalize_options(self) -> None:
        super().finalize_options()
        native_dir = Path(__file__).resolve().parent / "zylondb" / "native"
        has_native = native_dir.is_dir() and any(
            p.suffix in {".dll", ".so", ".dylib"} for p in native_dir.iterdir()
        )
        if has_native:
            self.root_is_pure = False
            override_plat = os.environ.get("ZYLON_WHEEL_PLAT")
            if override_plat:
                self.plat_name = override_plat
                self.plat_name_supplied = True

    def get_tag(self):
        python, abi, plat = super().get_tag()
        if not self.root_is_pure:
            # ctypes FFI is Python-version and ABI independent.
            return "py3", "none", plat
        return python, abi, plat


setup(cmdclass={"bdist_wheel": ZylonBdistWheel})
