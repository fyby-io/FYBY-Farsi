; ============================================================================
; FYBY Windows NSIS Installer Hooks — HiDPI GDI+ HighQualityBicubic Bitmaps
; ============================================================================
; Stock NSIS `LoadAndSetImage /RESIZETOFIT` and `SetBrandingImage /RESIZETOFIT`
; call Win32 `LoadImage()` which uses nearest-neighbor scaling. Under Tauri's
; `ManifestDPIAwareness PerMonitorV2` on 125%–300% displays, this causes severe
; pixelation on both the Welcome/Finish sidebar and inner page header banners.
;
; This hook resamples the 4x master bitmaps (`656x1256` sidebar, `600x228` header)
; to the exact DPI-scaled client pixel rectangle of each Static control using
; Win32 GDI+ (`InterpolationModeHighQualityBicubic` + `PixelOffsetModeHalf` +
; `WrapModeTileFlipXY`), falling back cleanly to stock NSIS scaling if GDI+ is
; unavailable.
; ============================================================================

!include LogicLib.nsh
!include nsDialogs.nsh

!macro FYBY_DEFINE_GDIPLUS_RESAMPLER UN
  Function ${UN}FybyLoadHighQualityBitmap
    ; Stack input: top = image file path, second = control HWND
    ; Stack output: top = new HBITMAP (0 on failure)
    System::Store "S"
    Pop $1 ; $1 = image file path
    Pop $0 ; $0 = control HWND

    StrCpy $R4 0 ; resulting HBITMAP (0 = failed)

    ; Read target Static control's exact DPI-scaled client pixel dimensions (w, h)
    System::Call '*(i 0, i 0, i 0, i 0)p.r4'
    ${If} $4 P= 0
      Goto done
    ${EndIf}
    System::Call 'user32::GetClientRect(p r0, p r4)i.r5'
    System::Call '*$4(i, i, i.r7, i.r8)' ; r7 = dstW, r8 = dstH
    System::Free $4
    ${If} $5 = 0
    ${OrIf} $7 <= 0
    ${OrIf} $8 <= 0
      Goto done
    ${EndIf}

    ; Start GDI+ (GdiplusStartupInput: version=1, callback=0, suppressBg=0, suppressExt=0)
    StrCpy $3 0
    System::Call '*(i 1, p 0, i 0, i 0)p.r4'
    ${If} $4 P= 0
      Goto done
    ${EndIf}
    System::Call 'gdiplus::GdiplusStartup(*p .r3, p r4, p 0)i.r5'
    System::Free $4
    ${If} $5 <> 0
    ${OrIf} $3 P= 0
      Goto done
    ${EndIf}

    StrCpy $6 0   ; src GpBitmap
    StrCpy $9 0   ; dst GpBitmap
    StrCpy $R0 0  ; GpGraphics
    StrCpy $R3 0  ; GpImageAttributes

    ; Load 4x master BMP from $PLUGINSDIR
    System::Call 'gdiplus::GdipCreateBitmapFromFile(w r1, *p .r6)i.r5'
    ${If} $5 <> 0
    ${OrIf} $6 P= 0
      Goto cleanup
    ${EndIf}

    System::Call 'gdiplus::GdipGetImageWidth(p r6, *i .R1)i'
    System::Call 'gdiplus::GdipGetImageHeight(p r6, *i .R2)i'
    ${If} $R1 <= 0
    ${OrIf} $R2 <= 0
      Goto cleanup
    ${EndIf}

    ; Create exact-size 32bpp ARGB destination bitmap (0x0026200A = PixelFormat32bppARGB)
    System::Call 'gdiplus::GdipCreateBitmapFromScan0(i r7, i r8, i 0, i 0x26200A, p 0, *p .r9)i.r5'
    ${If} $5 <> 0
    ${OrIf} $9 P= 0
      Goto cleanup
    ${EndIf}

    System::Call 'gdiplus::GdipGetImageGraphicsContext(p r9, *p .R0)i.r5'
    ${If} $5 <> 0
    ${OrIf} $R0 P= 0
      Goto cleanup
    ${EndIf}

    ; InterpolationModeHighQualityBicubic (7) + PixelOffsetModeHalf (4) + SmoothingModeHighQuality (2)
    System::Call 'gdiplus::GdipSetInterpolationMode(p R0, i 7)i'
    System::Call 'gdiplus::GdipSetPixelOffsetMode(p R0, i 4)i'
    System::Call 'gdiplus::GdipSetSmoothingMode(p R0, i 2)i'

    ; WrapModeTileFlipXY (3) eliminates dark edge bleed during bicubic resampling
    System::Call 'gdiplus::GdipCreateImageAttributes(*p .R3)i'
    ${If} $R3 P<> 0
      System::Call 'gdiplus::GdipSetImageAttributesWrapMode(p R3, i 3, i 0, i 0)i'
    ${EndIf}

    ; UnitPixel = 2
    System::Call 'gdiplus::GdipDrawImageRectRectI(p R0, p r6, i 0, i 0, i r7, i r8, i 0, i 0, i R1, i R2, i 2, p R3, p 0, p 0)i.r5'
    ${If} $5 <> 0
      Goto cleanup
    ${EndIf}

    ; Convert to native Win32 HBITMAP with FYBY obsidian background (#0B0708)
    System::Call 'gdiplus::GdipCreateHBITMAPFromBitmap(p r9, *p .R4, i 0xFF0B0708)i.r5'
    ${If} $5 <> 0
      StrCpy $R4 0
    ${EndIf}

    cleanup:
    ${If} $R3 P<> 0
      System::Call 'gdiplus::GdipDisposeImageAttributes(p R3)i'
    ${EndIf}
    ${If} $R0 P<> 0
      System::Call 'gdiplus::GdipDeleteGraphics(p R0)i'
    ${EndIf}
    ${If} $9 P<> 0
      System::Call 'gdiplus::GdipDisposeImage(p r9)i'
    ${EndIf}
    ${If} $6 P<> 0
      System::Call 'gdiplus::GdipDisposeImage(p r6)i'
    ${EndIf}
    System::Call 'gdiplus::GdiplusShutdown(p r3)'

    ; Attach exact-size HBITMAP directly to the Static control without mirroring Persian/Latin text in RTL
    ${If} $R4 P<> 0
      ; Set WS_EX_NOINHERITLAYOUT (0x00100000) and clear WS_EX_LAYOUTRTL (0x00400000 -> ~0xFFBFFFFF)
      System::Call 'user32::GetWindowLong(p r0, i -20)i.r2'
      IntOp $2 $2 | 0x00100000
      IntOp $2 $2 & 0xFFBFFFFF
      System::Call 'user32::SetWindowLong(p r0, i -20, i r2)i'
      ; Clear SS_REALSIZECONTROL (0x00000040 -> ~0xFFFFFFBF) so Win32 blits our exact-size bitmap 1:1
      System::Call 'user32::GetWindowLong(p r0, i -16)i.r2'
      IntOp $2 $2 & 0xFFFFFFBF
      System::Call 'user32::SetWindowLong(p r0, i -16, i r2)i'

      SendMessage $0 ${STM_SETIMAGE} ${IMAGE_BITMAP} $R4 $R5
      ${If} $R5 P<> 0
        System::Call 'gdi32::DeleteObject(p R5)'
      ${EndIf}
      System::Call 'user32::InvalidateRect(p r0, p 0, i 1)i'
    ${EndIf}

    done:
    Push $R4
    System::Store "L"
  FunctionEnd
!macroend

!insertmacro FYBY_DEFINE_GDIPLUS_RESAMPLER ""
!insertmacro FYBY_DEFINE_GDIPLUS_RESAMPLER "un."

!macro FYBY_SetHighQualityBitmap CONTROL IMAGE HANDLE
  Push "${CONTROL}"
  Push "${IMAGE}"
  !ifdef __UNINSTALL__
    Call un.FybyLoadHighQualityBitmap
  !else
    Call FybyLoadHighQualityBitmap
  !endif
  Pop ${HANDLE}
  ${If} ${HANDLE} P= 0
    LoadAndSetImage /STRINGID /RESIZETOFIT "${CONTROL}" ${IMAGE_BITMAP} ${LR_LOADFROMFILE} "${IMAGE}" ${HANDLE}
  ${EndIf}
!macroend

!ifdef NSD_SetStretchedImage
  !undef NSD_SetStretchedImage
!endif
!define NSD_SetStretchedImage `!insertmacro FYBY_SetHighQualityBitmap `

!ifndef MUI_CUSTOMFUNCTION_GUIINIT
  !define MUI_CUSTOMFUNCTION_GUIINIT FybyOnGuiInit
!endif
Function FybyOnGuiInit
  System::Store "S"
  GetDlgItem $0 $HWNDPARENT 1046
  ${If} $0 P<> 0
  ${AndIf} ${FileExists} "$PLUGINSDIR\modern-header.bmp"
    Push $0
    Push "$PLUGINSDIR\modern-header.bmp"
    Call FybyLoadHighQualityBitmap
    Pop $0
  ${EndIf}
  System::Store "L"
FunctionEnd

!ifndef MUI_CUSTOMFUNCTION_UNGUIINIT
  !define MUI_CUSTOMFUNCTION_UNGUIINIT un.FybyOnGuiInit
!endif
Function un.FybyOnGuiInit
  System::Store "S"
  GetDlgItem $0 $HWNDPARENT 1046
  ${If} $0 P<> 0
  ${AndIf} ${FileExists} "$PLUGINSDIR\modern-header.bmp"
    Push $0
    Push "$PLUGINSDIR\modern-header.bmp"
    Call un.FybyLoadHighQualityBitmap
    Pop $0
  ${EndIf}
  System::Store "L"
FunctionEnd
