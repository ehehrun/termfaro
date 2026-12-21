import { createHash } from "node:crypto";
import { readFileSync, renameSync, unlinkSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const version = "5.5.0";
const sourceInputBefore = `  protected _inputEvent(ev: InputEvent): boolean {
    // Only support emoji IMEs when screen reader mode is disabled as the event must bubble up to
    // support reading out character input which can doubling up input characters
    // Based on these event traces: https://github.com/xtermjs/xterm.js/issues/3679
    if (ev.data && ev.inputType === 'insertText' && (!ev.composed || !this._keyDownSeen) && !this.optionsService.rawOptions.screenReaderMode) {
      if (this._keyPressHandled) {
        return false;
      }

      // The key was handled so clear the dead key state, otherwise certain keystrokes like arrow
      // keys could be ignored
      this._unprocessedDeadKey = false;

      const text = ev.data;
      this.coreService.triggerDataEvent(text, true);

      this.cancel(ev);
      return true;
    }

    return false;
  }`;
const sourceInputAfter = `  protected _inputEvent(ev: InputEvent): boolean {
    if (this.optionsService.rawOptions.screenReaderMode || ev.isComposing ||
        this._compositionHelper!.isComposing || this._compositionHelper!.isSendingComposition) {
      return false;
    }

    // Native committed input can precede its keydown on macOS; key rollover is not composition.
    let text: string;
    switch (ev.inputType) {
      case 'insertText':
        if (!ev.data) return false;
        text = ev.data;
        break;
      case 'deleteContentBackward':
        text = C0.DEL;
        break;
      case 'deleteContentForward':
        text = C0.ESC + '[3~';
        break;
      default:
        return false;
    }

    this._unprocessedDeadKey = false;
    this.coreService.triggerDataEvent(text, true);
    this.cancel(ev, true);
    return true;
  }`;
const bundleInputBefore =
  '_inputEvent(e){if(e.data&&"insertText"===e.inputType&&(!e.composed||!this._keyDownSeen)&&!this.optionsService.rawOptions.screenReaderMode){if(this._keyPressHandled)return!1;this._unprocessedDeadKey=!1;const t=e.data;return this.coreService.triggerDataEvent(t,!0),this.cancel(e),!0}return!1}';
const bundleInputAfter =
  '_inputEvent(e){if(this.optionsService.rawOptions.screenReaderMode||e.isComposing||this._compositionHelper.isComposing||this._compositionHelper.isSendingComposition)return!1;let t;switch(e.inputType){case"insertText":if(!e.data)return!1;t=e.data;break;case"deleteContentBackward":t=D.C0.DEL;break;case"deleteContentForward":t=D.C0.ESC+"[3~";break;default:return!1}return this._unprocessedDeadKey=!1,this.coreService.triggerDataEvent(t,!0),this.cancel(e,!0),!0}';

const targets = {
  "lib/xterm.js": {
    original:
      "1f991ac3b4b283ebf96e60ae23a00a52765dd3a2e46fa6fdda9f1aab032f7495",
    previous:
      "969a525e341c4bbe2da9564ea81a8c624a4c59fbbe782a7d9a0944189b208f4f",
    patched: "3feb683152da4abe53c6949503b3d1aec5569afada39b99b313e48dc32931cf3",
    followUps: [
      [
        "this._isSendingComposition=!1,this._compositionPosition={start:0,end:0}",
        "this._isSendingComposition=!1,this._sendCompositionTimeout=void 0,this._compositionPosition={start:0,end:0}",
      ],
      [
        "compositionstart(){this._isComposing=!0,this._compositionPosition.start=this._textarea.value.length,",
        "compositionstart(){this._isSendingComposition&&this._finalizeComposition(!1),this._isComposing=!0,this._compositionPosition.start=this._textarea.value.length,this._compositionPosition.end=this._compositionPosition.start,",
      ],
      [
        "this.updateCompositionElements(),setTimeout((()=>{this._compositionPosition.end=this._textarea.value.length}),0)",
        "this.updateCompositionElements()",
      ],
      [
        "compositionend(){this._finalizeComposition(!0)}",
        "compositionend(){this._isComposing&&this._finalizeComposition(!0)}",
      ],
      [
        '_finalizeComposition(e){if(this._compositionView.classList.remove("active"),this._isComposing=!1,e){const e={start:this._compositionPosition.start,end:this._compositionPosition.end};this._isSendingComposition=!0,setTimeout((()=>{if(this._isSendingComposition){let t;this._isSendingComposition=!1,e.start+=this._dataAlreadySent.length,t=this._isComposing?this._textarea.value.substring(e.start,e.end):this._textarea.value.substring(e.start),t.length>0&&this._coreService.triggerDataEvent(t,!0)}}),0)}else{this._isSendingComposition=!1;const e=this._textarea.value.substring(this._compositionPosition.start,this._compositionPosition.end);this._coreService.triggerDataEvent(e,!0)}}',
        '_finalizeComposition(e){if(void 0!==this._sendCompositionTimeout&&(clearTimeout(this._sendCompositionTimeout),this._sendCompositionTimeout=void 0),this._compositionView.classList.remove("active"),this._isComposing=!1,this._compositionPosition.end=this._textarea.value.length,e){const e=this._compositionPosition.start;this._isSendingComposition=!0,this._sendCompositionTimeout=setTimeout((()=>{this._sendCompositionTimeout=void 0,this._isSendingComposition=!1;const t=this._textarea.value.substring(e+this._dataAlreadySent.length);t.length>0&&this._coreService.triggerDataEvent(t,!0)}),0)}else{this._isSendingComposition=!1;const e=this._textarea.value.substring(this._compositionPosition.start,this._compositionPosition.end);e.length>0&&this._coreService.triggerDataEvent(e,!0)}}',
      ],
    ],
    replacements: [
      [bundleInputBefore, bundleInputAfter],
      [
        "this._keyPressHandled=!0,this._unprocessedDeadKey=!1,0))}_inputEvent(e)",
        "this._keyPressHandled=!0,this._unprocessedDeadKey=!1,this.optionsService.rawOptions.screenReaderMode||this.cancel(e,!0),0))}_inputEvent(e)",
      ],
      [
        "get isComposing(){return this._isComposing}constructor",
        "get isComposing(){return this._isComposing}get isSendingComposition(){return this._isSendingComposition}constructor",
      ],
      [
        "return 229!==e.keyCode||(this._handleAnyTextareaChanges(),!1)",
        "return 229!==e.keyCode||(this._optionsService.rawOptions.screenReaderMode&&this._handleAnyTextareaChanges(),!1)",
      ],
      ["\n//# sourceMappingURL=xterm.js.map", ""],
    ],
  },
  "src/browser/Terminal.ts": {
    original:
      "99a94d361a0b7a5712b10c2f067f4504e806a2ab39d1aaf8d3e58db48b30fa19",
    previous:
      "f5b7dfb2ccad01b47aa790870c602d37a8b031e0491db58655490c59fd4941b9",
    patched: "f5b7dfb2ccad01b47aa790870c602d37a8b031e0491db58655490c59fd4941b9",
    followUps: [],
    replacements: [
      [sourceInputBefore, sourceInputAfter],
      [
        `    this._unprocessedDeadKey = false;

    return true;
  }

  /**
   * Handle an input event.`,
        `    this._unprocessedDeadKey = false;

    if (!this.optionsService.rawOptions.screenReaderMode) {
      this.cancel(ev, true);
    }
    return true;
  }

  /**
   * Handle an input event.`,
      ],
    ],
  },
  "src/browser/input/CompositionHelper.ts": {
    original:
      "ae8b41615a9278b3dba36a0c09e6fb83f83b16e0a9395fe3b9ec27c230a72aa6",
    previous:
      "bda5e5b5508b43b8045abc37a8f3481788a0c887bc88fcbfb52820143c99b069",
    patched: "cf18c577831c6830fd27c6a28eda0791d8484bfe745f49f57510276c5a04c702",
    followUps: [
      [
        "  private _isSendingComposition: boolean;",
        `  private _isSendingComposition: boolean;
  private _sendCompositionTimeout: ReturnType<typeof setTimeout> | undefined;`,
      ],
      [
        `    this._isSendingComposition = false;
    this._compositionPosition =`,
        `    this._isSendingComposition = false;
    this._sendCompositionTimeout = undefined;
    this._compositionPosition =`,
      ],
      [
        `  public compositionstart(): void {
    this._isComposing = true;
    this._compositionPosition.start = this._textarea.value.length;`,
        `  public compositionstart(): void {
    if (this._isSendingComposition) {
      this._finalizeComposition(false);
    }
    this._isComposing = true;
    this._compositionPosition.start = this._textarea.value.length;
    this._compositionPosition.end = this._compositionPosition.start;`,
      ],
      [
        `    this.updateCompositionElements();
    setTimeout(() => {
      this._compositionPosition.end = this._textarea.value.length;
    }, 0);`,
        "    this.updateCompositionElements();",
      ],
      [
        `  public compositionend(): void {
    this._finalizeComposition(true);
  }`,
        `  public compositionend(): void {
    if (this._isComposing) {
      this._finalizeComposition(true);
    }
  }`,
      ],
      [
        `  private _finalizeComposition(waitForPropagation: boolean): void {
    this._compositionView.classList.remove('active');
    this._isComposing = false;

    if (!waitForPropagation) {
      // Cancel any delayed composition send requests and send the input immediately.
      this._isSendingComposition = false;
      const input = this._textarea.value.substring(this._compositionPosition.start, this._compositionPosition.end);
      this._coreService.triggerDataEvent(input, true);
    } else {
      // Make a deep copy of the composition position here as a new compositionstart event may
      // fire before the setTimeout executes.
      const currentCompositionPosition = {
        start: this._compositionPosition.start,
        end: this._compositionPosition.end
      };

      // Since composition* events happen before the changes take place in the textarea on most
      // browsers, use a setTimeout with 0ms time to allow the native compositionend event to
      // complete. This ensures the correct character is retrieved.
      // This solution was used because:
      // - The compositionend event's data property is unreliable, at least on Chromium
      // - The last compositionupdate event's data property does not always accurately describe
      //   the character, a counter example being Korean where an ending consonsant can move to
      //   the following character if the following input is a vowel.
      this._isSendingComposition = true;
      setTimeout(() => {
        // Ensure that the input has not already been sent
        if (this._isSendingComposition) {
          this._isSendingComposition = false;
          let input;
          // Add length of data already sent due to keydown event,
          // otherwise input characters can be duplicated. (Issue #3191)
          currentCompositionPosition.start += this._dataAlreadySent.length;
          if (this._isComposing) {
            // Use the end position to get the string if a new composition has started.
            input = this._textarea.value.substring(currentCompositionPosition.start, currentCompositionPosition.end);
          } else {
            // Don't use the end position here in order to pick up any characters after the
            // composition has finished, for example when typing a non-composition character
            // (eg. 2) after a composition character.
            input = this._textarea.value.substring(currentCompositionPosition.start);
          }
          if (input.length > 0) {
            this._coreService.triggerDataEvent(input, true);
          }
        }
      }, 0);
    }
  }
`,
        `  private _finalizeComposition(waitForPropagation: boolean): void {
    if (this._sendCompositionTimeout !== undefined) {
      clearTimeout(this._sendCompositionTimeout);
      this._sendCompositionTimeout = undefined;
    }
    this._compositionView.classList.remove('active');
    this._isComposing = false;
    this._compositionPosition.end = this._textarea.value.length;

    if (!waitForPropagation) {
      this._isSendingComposition = false;
      const input = this._textarea.value.substring(this._compositionPosition.start, this._compositionPosition.end);
      if (input.length > 0) {
        this._coreService.triggerDataEvent(input, true);
      }
    } else {
      // A new composition flushes this range before replacing its start and cancels this owner.
      const start = this._compositionPosition.start;
      this._isSendingComposition = true;
      this._sendCompositionTimeout = setTimeout(() => {
        this._sendCompositionTimeout = undefined;
        this._isSendingComposition = false;
        const input = this._textarea.value.substring(start + this._dataAlreadySent.length);
        if (input.length > 0) {
          this._coreService.triggerDataEvent(input, true);
        }
      }, 0);
    }
  }
`,
      ],
    ],
    replacements: [
      [
        "  public get isComposing(): boolean { return this._isComposing; }",
        "  public get isComposing(): boolean { return this._isComposing; }\n  public get isSendingComposition(): boolean { return this._isSendingComposition; }",
      ],
      [
        `      this._handleAnyTextareaChanges();
      return false;`,
        `      if (this._optionsService.rawOptions.screenReaderMode) {
        this._handleAnyTextareaChanges();
      }
      return false;`,
      ],
    ],
  },
  "src/browser/Types.d.ts": {
    original:
      "34829958b6c03b4c7ffb59d8055b2c57be5abdd0e7396e0183233cd02aebeea7",
    previous:
      "2e9f60085d12fe7d9897bb172fe321933baee036554eb01b889dc8f74bc61f23",
    patched: "2e9f60085d12fe7d9897bb172fe321933baee036554eb01b889dc8f74bc61f23",
    followUps: [],
    replacements: [
      [
        "  readonly isComposing: boolean;",
        "  readonly isComposing: boolean;\n  readonly isSendingComposition: boolean;",
      ],
    ],
  },
};

export const transferPatches = {
  "lib/xterm.js": {
    base: "3feb683152da4abe53c6949503b3d1aec5569afada39b99b313e48dc32931cf3",
    previous: "e93db52a5a9c3620a6ae1a945570f5d9a6fcddaa87a8dd307bbb773dc8051ae8",
    legacy: "0ac47763f8b6291f89b08d9007b2c5ad41325ba8bebf5cef47177741aecfc57f",
    patched: "a2f69e5e09f1440e7266ba4874e270df6daca139d415bd04604a6e393be9e59b",
    followUps: [
      [
        "this.coreService.isCursorInitialized=e.cursorInitialized",
        "this.coreService.isCursorInitialized||=e.cursorInitialized",
      ],
    ],
    replacements: [
      [
        "get element(){return this._core.element}",
        "get termfaroTransferState(){return this._core.termfaroTransferState}termfaroRestoreCheckpoint(e){this._core.termfaroRestoreCheckpoint(e)}get element(){return this._core.element}",
      ],
      [
        "_inputEvent(e){",
        "get termfaroTransferState(){const e=t=>({savedX:t.savedX,savedY:t.savedY,savedCurAttrData:{fg:t.savedCurAttrData.fg,bg:t.savedCurAttrData.bg,extended:{underlineStyle:t.savedCurAttrData.extended.underlineStyle,underlineColor:t.savedCurAttrData.extended.underlineColor,underlineVariantOffset:t.savedCurAttrData.extended.underlineVariantOffset,urlId:t.savedCurAttrData.extended.urlId}},tabs:{...t.tabs}});return{ready:this._inputHandler.isTransferReady,composing:this._compositionHelper!==void 0&&(this._compositionHelper.isComposing||this._compositionHelper.isSendingComposition),charsetSupported:this._charsetService.isDefault&&this.buffers.normal.savedCharset===void 0&&this.buffers.alt.savedCharset===void 0,hasLinks:this._oscLinkService.hasLinks||this._inputHandler.getAttrData().extended.urlId!==0||this.buffers.normal.savedCurAttrData.extended.urlId!==0||this.buffers.alt.savedCurAttrData.extended.urlId!==0,cursorHidden:this.coreService.isCursorHidden,mouseEncoding:this.coreMouseService.activeEncoding,normalScrollTop:this.buffers.normal.scrollTop,normalScrollBottom:this.buffers.normal.scrollBottom,alternateScrollTop:this.buffers.alt.scrollTop,alternateScrollBottom:this.buffers.alt.scrollBottom,checkpoint:{normal:e(this.buffers.normal),alternate:e(this.buffers.alt),joinState:this._inputHandler.transferJoinState,cursorInitialized:this.coreService.isCursorInitialized}}}termfaroRestoreCheckpoint(e){const t=(r,a)=>{r.savedX=a.savedX,r.savedY=a.savedY,r.savedCurAttrData.fg=a.savedCurAttrData.fg,r.savedCurAttrData.bg=a.savedCurAttrData.bg,Object.assign(r.savedCurAttrData.extended,a.savedCurAttrData.extended),r.tabs={...a.tabs}};t(this.buffers.normal,e.normal),t(this.buffers.alt,e.alternate),this.coreService.isCursorInitialized=e.cursorInitialized,this._inputHandler.transferJoinState=e.joinState}_inputEvent(e){",
      ],
      [
        "getAttrData(){return this._curAttrData}",
        "get isTransferReady(){return!this._parseStack.paused&&this._parser.currentState===0&&this._utf8Decoder.interim[0]===0&&this._stringDecoder.isComplete}get transferJoinState(){return this._parser.precedingJoinState}set transferJoinState(e){this._parser.precedingJoinState=e}getAttrData(){return this._curAttrData}",
      ],
      [
        "t.StringToUtf32=class{constructor(){this._interim=0}",
        "t.StringToUtf32=class{get isComplete(){return 0===this._interim}constructor(){this._interim=0}",
      ],
      [
        "setgLevel(e){this.glevel=e,this.charset=this._charsets[e]}",
        "get isDefault(){return 0===this.glevel&&this._charsets.every(e=>void 0===e)}setgLevel(e){this.glevel=e,this.charset=this._charsets[e]}",
      ],
      [
        "registerLink(e){const t=this._bufferService.buffer;",
        "get hasLinks(){return 0!==this._dataByLinkId.size}registerLink(e){const t=this._bufferService.buffer;",
      ],
    ],
  },
  "src/browser/public/Terminal.ts": {
    base: "83ba25ba4b18dead0c56eda930f2b33f20a8648bbc4702bfd465cc7c035bb250",
    legacy: "8964074185ba66e2ab1997420f0625ae677fc61dce842e2f88a3a288f784d7c8",
    patched: "ce80218374d1fe293934b0e57084ffe16f7d61bb86d7a91d514e880da23f02d0",
    replacements: [
      [
        "  public get element(): HTMLElement | undefined { return this._core.element; }",
        "  public get termfaroTransferState(): import('@xterm/xterm').ITermfaroTransferState { return (this._core as TerminalCore).termfaroTransferState; }\n  public termfaroRestoreCheckpoint(state: import('@xterm/xterm').ITermfaroTransferCheckpoint): void { (this._core as TerminalCore).termfaroRestoreCheckpoint(state); }\n  public get element(): HTMLElement | undefined { return this._core.element; }",
      ],
    ],
  },
  "src/browser/Terminal.ts": {
    base: "f5b7dfb2ccad01b47aa790870c602d37a8b031e0491db58655490c59fd4941b9",
    previous: "773f46fa1e4b16ecfa9420b175b137d623404568d1e853226917f0e83c6c2e03",
    legacy: "49d817c0af30d67be078f7d42cc0d738241001e1f9de70a37f29dd4f5bb11ab5",
    patched: "cde89f8b04bdd2d633c3554e654aed9690497b0da5f798a145e226d68316b0c6",
    followUps: [
      [
        "    this.coreService.isCursorInitialized = state.cursorInitialized;",
        "    // Focus can initialize the receiving cursor while the snapshot is replayed.\n    this.coreService.isCursorInitialized ||= state.cursorInitialized;",
      ],
    ],
    replacements: [
      [
        "  protected _inputEvent(ev: InputEvent): boolean {",
        "  public get termfaroTransferState(): import('@xterm/xterm').ITermfaroTransferState {\n    const bufferState = (buffer: IBuffer): import('@xterm/xterm').ITermfaroBufferCheckpoint => ({\n      savedX: buffer.savedX, savedY: buffer.savedY,\n      savedCurAttrData: {\n        fg: buffer.savedCurAttrData.fg, bg: buffer.savedCurAttrData.bg,\n        extended: {\n          underlineStyle: buffer.savedCurAttrData.extended.underlineStyle,\n          underlineColor: buffer.savedCurAttrData.extended.underlineColor,\n          underlineVariantOffset: buffer.savedCurAttrData.extended.underlineVariantOffset,\n          urlId: buffer.savedCurAttrData.extended.urlId\n        }\n      },\n      tabs: { ...buffer.tabs }\n    });\n    return {\n      ready: this._inputHandler.isTransferReady,\n      composing: this._compositionHelper !== undefined && (this._compositionHelper.isComposing || this._compositionHelper.isSendingComposition),\n      charsetSupported: (this._charsetService as import('common/services/CharsetService').CharsetService).isDefault && this.buffers.normal.savedCharset === undefined && this.buffers.alt.savedCharset === undefined,\n      hasLinks: (this._oscLinkService as import('common/services/OscLinkService').OscLinkService).hasLinks || this._inputHandler.getAttrData().extended.urlId !== 0 || this.buffers.normal.savedCurAttrData.extended.urlId !== 0 || this.buffers.alt.savedCurAttrData.extended.urlId !== 0,\n      cursorHidden: this.coreService.isCursorHidden,\n      mouseEncoding: this.coreMouseService.activeEncoding,\n      normalScrollTop: this.buffers.normal.scrollTop,\n      normalScrollBottom: this.buffers.normal.scrollBottom,\n      alternateScrollTop: this.buffers.alt.scrollTop,\n      alternateScrollBottom: this.buffers.alt.scrollBottom,\n      checkpoint: { normal: bufferState(this.buffers.normal), alternate: bufferState(this.buffers.alt), joinState: this._inputHandler.transferJoinState, cursorInitialized: this.coreService.isCursorInitialized }\n    };\n  }\n\n  public termfaroRestoreCheckpoint(state: import('@xterm/xterm').ITermfaroTransferCheckpoint): void {\n    const restore = (buffer: IBuffer, saved: import('@xterm/xterm').ITermfaroBufferCheckpoint): void => {\n      buffer.savedX = saved.savedX; buffer.savedY = saved.savedY;\n      buffer.savedCurAttrData.fg = saved.savedCurAttrData.fg;\n      buffer.savedCurAttrData.bg = saved.savedCurAttrData.bg;\n      Object.assign(buffer.savedCurAttrData.extended, saved.savedCurAttrData.extended);\n      buffer.tabs = { ...saved.tabs };\n    };\n    restore(this.buffers.normal, state.normal);\n    restore(this.buffers.alt, state.alternate);\n    this._inputHandler.transferJoinState = state.joinState;\n    this.coreService.isCursorInitialized = state.cursorInitialized;\n  }\n\n  protected _inputEvent(ev: InputEvent): boolean {",
      ],
    ],
  },
  "src/common/InputHandler.ts": {
    base: "a8747a8385cf5bacd4f43587acb82ab395c58d3de0c45296a4888786f513377b",
    patched: "334ad46fcb2df33eaa656d71f0eb3d728a72e509756a9e599304a96f6d428812",
    replacements: [
      [
        "  public getAttrData(): IAttributeData { return this._curAttrData; }",
        "  public get isTransferReady(): boolean {\n    return !this._parseStack.paused && this._parser.currentState === 0 &&\n      this._utf8Decoder.interim[0] === 0 && this._stringDecoder.isComplete;\n  }\n  public get transferJoinState(): number { return this._parser.precedingJoinState; }\n  public set transferJoinState(value: number) { this._parser.precedingJoinState = value; }\n  public getAttrData(): IAttributeData { return this._curAttrData; }",
      ],
    ],
  },
  "src/common/input/TextDecoder.ts": {
    base: "5525e81038fe01399b47862f86be4d6fd30422a98cf871b2e8ed8a81f06f436a",
    patched: "bc9ecfb6a2d053e0ec57d8d785132c7062fe7efb7a665d8bd290821e303b95d8",
    replacements: [
      [
        "  private _interim: number = 0;",
        "  private _interim: number = 0;\n  public get isComplete(): boolean { return this._interim === 0; }",
      ],
    ],
  },
  "src/common/services/CharsetService.ts": {
    base: "713b3ee7028605cf2637603df8f23c96aade132311d75c638d2851a5be7ba82b",
    patched: "e3429cbd1bab4bac400b21d24db3704fb97da73dfe0f4094983d735556694e0d",
    replacements: [
      [
        "  public reset(): void {",
        "  public get isDefault(): boolean { return this.glevel === 0 && this._charsets.every(charset => charset === undefined); }\n\n  public reset(): void {",
      ],
    ],
  },
  "src/common/services/OscLinkService.ts": {
    base: "559eae342ee18934af8e1e22f6f03425f229b71a0161eb6de304863f4e2ebcda",
    patched: "817796bd765dafd4c67cc0ec3732513666c9674e79041e1db9e5e16a4647f410",
    replacements: [
      [
        "  public registerLink(data: IOscLinkData): number {",
        "  public get hasLinks(): boolean { return this._dataByLinkId.size !== 0; }\n\n  public registerLink(data: IOscLinkData): number {",
      ],
    ],
  },
  "typings/xterm.d.ts": {
    base: "3a1b1b8dbb8af95cb073ac31c9ce24389b7df52722983dad4859f34b413ab5a0",
    legacy: "33f97700ba77a2f4b4d43aca1c103c4a02d72e969ca49227482fe515c64d80ce",
    patched: "d0a940522167f1fc1e1988dc5582aa202a311e2337682d8c5486c0f5ec56bdc9",
    replacements: [
      [
        "  export class Terminal implements IDisposable {",
        "  export interface ITermfaroBufferCheckpoint {\n    savedX: number; savedY: number;\n    savedCurAttrData: { fg: number; bg: number; extended: { underlineStyle: number; underlineColor: number; underlineVariantOffset: number; urlId: number } };\n    tabs: { [column: number]: boolean | undefined };\n  }\n  export interface ITermfaroTransferCheckpoint {\n    normal: ITermfaroBufferCheckpoint; alternate: ITermfaroBufferCheckpoint; joinState: number; cursorInitialized: boolean;\n  }\n  export interface ITermfaroTransferState {\n    ready: boolean; composing: boolean; charsetSupported: boolean; hasLinks: boolean;\n    cursorHidden: boolean; mouseEncoding: string;\n    normalScrollTop: number; normalScrollBottom: number;\n    alternateScrollTop: number; alternateScrollBottom: number;\n    checkpoint: ITermfaroTransferCheckpoint;\n  }\n  export class Terminal implements IDisposable {\n    readonly termfaroTransferState: ITermfaroTransferState;\n    termfaroRestoreCheckpoint(state: ITermfaroTransferCheckpoint): void;",
      ],
    ],
  },
};

export const selectionPatches = {
  "lib/xterm.js": {
    base: "a2f69e5e09f1440e7266ba4874e270df6daca139d415bd04604a6e393be9e59b",
    previous: "e3ff8865f5b36829ffd49de85466e7ef495f6d83cf8e0feaa26219acc98ea02e",
    patched: "7f66d15e351f8483884386c3040ca0e76ddcc2ab82ed6a094923a3c5fd4be80e",
    followUps: [
      [
        "macOptionClickForcesSelection:!1,",
        "macOptionClickForcesSelection:!1,termfaroMouseSelection:!1,",
      ],
      [
        "shouldForceSelection(e){return d.isMac?e.altKey&&this._optionsService.rawOptions.macOptionClickForcesSelection:e.shiftKey}",
        "shouldForceSelection(e){return this._optionsService.rawOptions.termfaroMouseSelection?0===e.button&&!e.altKey:d.isMac?e.altKey&&this._optionsService.rawOptions.macOptionClickForcesSelection:e.shiftKey}",
      ],
      [
        "this._enabled&&e.shiftKey?this._handleIncrementalClick(e)",
        "(this._enabled||this._optionsService.rawOptions.termfaroMouseSelection)&&e.shiftKey?this._handleIncrementalClick(e)",
      ],
      [
        "alt:t.altKey,shift:t.shiftKey",
        "alt:t.altKey&&(!e.optionsService.rawOptions.termfaroMouseSelection||4===s),shift:t.shiftKey",
      ],
      [
        "mousemove:e=>{e.buttons||i(e)}",
        "mousemove:e=>{e.buttons||this.optionsService.rawOptions.termfaroMouseSelection&&!e.altKey||i(e)}",
      ],
      [
        "this.selectionText.length<=1&&t<500&&e.altKey&&this._optionsService.rawOptions.altClickMovesCursor",
        "this.selectionText.length<=1&&t<500&&e.altKey&&this._optionsService.rawOptions.altClickMovesCursor&&(!this._optionsService.rawOptions.termfaroMouseSelection||this._enabled)",
      ],
    ],
    replacements: [
      [
        "this._mouseDownTimeStamp=0,this._oldHasSelection=",
        "this._mouseDownTimeStamp=0,this._lastMousePosition=void 0,this._oldHasSelection=",
      ],
      [
        "e.preventDefault(),this._dragScrollAmount=0,this._enabled&&e.shiftKey?",
        "e.preventDefault(),this._dragScrollAmount=0,this._lastMousePosition={clientX:e.clientX,clientY:e.clientY},this._enabled&&e.shiftKey?",
      ],
      [
        "_removeMouseDownListeners(){this._screenElement.ownerDocument",
        "_removeMouseDownListeners(){this._lastMousePosition=void 0,this._screenElement.ownerDocument",
      ],
      [
        "_handleMouseMove(e){if(e.stopImmediatePropagation(),!this._model.selectionStart)return;",
        "_handleMouseMove(e){e.stopImmediatePropagation(),this._updateSelection(e)}_updateSelection(e){if(!this._model.selectionStart)return;this._lastMousePosition={clientX:e.clientX,clientY:e.clientY};",
      ],
      [
        "_handleMouseUp(e){const t=e.timeStamp-this._mouseDownTimeStamp;",
        "_handleMouseUp(e){if(0!==e.button)return;const t=e.timeStamp-this._mouseDownTimeStamp;if(this._lastMousePosition){const t=this._getMouseBufferCoords(e),i=this._getMouseBufferCoords(this._lastMousePosition);t&&i&&(t[0]!==i[0]||t[1]!==i[1]||Math.sign(this._getMouseEventScrollAmount(e))!==Math.sign(this._getMouseEventScrollAmount(this._lastMousePosition)))&&this._updateSelection(e)}",
      ],
    ],
  },
  "src/browser/services/SelectionService.ts": {
    base: "ed83820d24ee36c75d67209a808c45f11aab6d63730b3baf7715f654bbaa40ba",
    previous: "c4ceac119004f0ce35d906edc6bd983ba50a18349ff49469e99f65fa712a70b9",
    patched: "c3ab86a2d81187f27b80a669bc85d353a161254fb1f3e7cbc08e14622db27112",
    followUps: [
      [
        "  public shouldForceSelection(event: MouseEvent): boolean {\n    if (Browser.isMac)",
        "  public shouldForceSelection(event: MouseEvent): boolean {\n    if (this._optionsService.rawOptions.termfaroMouseSelection) {\n      return event.button === 0 && !event.altKey;\n    }\n    if (Browser.isMac)",
      ],
      [
        "    if (this._enabled && event.shiftKey) {",
        "    if ((this._enabled || this._optionsService.rawOptions.termfaroMouseSelection) && event.shiftKey) {",
      ],
      [
        "    if (this.selectionText.length <= 1 && timeElapsed < ALT_CLICK_MOVE_CURSOR_TIME && event.altKey && this._optionsService.rawOptions.altClickMovesCursor) {",
        "    if (this.selectionText.length <= 1 && timeElapsed < ALT_CLICK_MOVE_CURSOR_TIME && event.altKey && this._optionsService.rawOptions.altClickMovesCursor &&\n        (!this._optionsService.rawOptions.termfaroMouseSelection || this._enabled)) {",
      ],
    ],
    replacements: [
      [
        "  private _mouseDownTimeStamp: number = 0;",
        "  private _mouseDownTimeStamp: number = 0;\n  private _lastMousePosition: Pick<MouseEvent, 'clientX' | 'clientY'> | undefined;",
      ],
      [
        "  private _getMouseBufferCoords(event: MouseEvent): [number, number] | undefined {",
        "  private _getMouseBufferCoords(event: Pick<MouseEvent, 'clientX' | 'clientY'>): [number, number] | undefined {",
      ],
      [
        "  private _getMouseEventScrollAmount(event: MouseEvent): number {",
        "  private _getMouseEventScrollAmount(event: Pick<MouseEvent, 'clientX' | 'clientY'>): number {",
      ],
      [
        "    // Reset drag scroll state\n    this._dragScrollAmount = 0;",
        "    // Reset drag scroll state\n    this._dragScrollAmount = 0;\n    this._lastMousePosition = { clientX: event.clientX, clientY: event.clientY };",
      ],
      [
        "  private _removeMouseDownListeners(): void {\n    if (this._screenElement.ownerDocument)",
        "  private _removeMouseDownListeners(): void {\n    this._lastMousePosition = undefined;\n    if (this._screenElement.ownerDocument)",
      ],
      [
        "    event.stopImmediatePropagation();\n\n    // Do nothing if there is no selection start,",
        "    event.stopImmediatePropagation();\n    this._updateSelection(event);\n  }\n\n  private _updateSelection(event: MouseEvent): void {\n    // Do nothing if there is no selection start,",
      ],
      [
        "    // Record the previous position so we know whether to redraw the selection\n    // at the end.",
        "    this._lastMousePosition = { clientX: event.clientX, clientY: event.clientY };\n\n    // Record the previous position so we know whether to redraw the selection\n    // at the end.",
      ],
      [
        "  private _handleMouseUp(event: MouseEvent): void {\n    const timeElapsed = event.timeStamp - this._mouseDownTimeStamp;",
        `  private _handleMouseUp(event: MouseEvent): void {
    if (event.button !== 0) {
      return;
    }
    const timeElapsed = event.timeStamp - this._mouseDownTimeStamp;
    // Mouseup can carry a newer endpoint than the last delivered mousemove.
    // Project both positions now so autoscroll and sub-cell jitter keep click selections intact.
    if (this._lastMousePosition) {
      const coordinates = this._getMouseBufferCoords(event);
      const previousCoordinates = this._getMouseBufferCoords(this._lastMousePosition);
      if (coordinates && previousCoordinates &&
          (coordinates[0] !== previousCoordinates[0] || coordinates[1] !== previousCoordinates[1] ||
           Math.sign(this._getMouseEventScrollAmount(event)) !== Math.sign(this._getMouseEventScrollAmount(this._lastMousePosition)))) {
        this._updateSelection(event);
      }
    }`,
      ],
    ],
  },
  "src/browser/Terminal.ts": {
    base: "cde89f8b04bdd2d633c3554e654aed9690497b0da5f798a145e226d68316b0c6",
    patched: "d5984e9b6809bc1c3b21f2bf1466da7270b371759bbf8d3b4f87b3785bab7704",
    replacements: [
      [
        "        alt: ev.altKey,\n        shift: ev.shiftKey",
        "        alt: ev.altKey && (!self.optionsService.rawOptions.termfaroMouseSelection || but === CoreMouseButton.WHEEL),\n        shift: ev.shiftKey",
      ],
      [
        "      mousemove: (ev: MouseEvent) => {\n        // deal only with move without any button\n        if (!ev.buttons)",
        "      mousemove: (ev: MouseEvent) => {\n        // Unmodified hover must not clear a local selection through a remote mouse report.\n        if (!ev.buttons && (!this.optionsService.rawOptions.termfaroMouseSelection || ev.altKey))",
      ],
    ],
  },
  "src/common/services/OptionsService.ts": {
    base: "95a4a7bca774c579cd3013d2e7134a8180549b9f35aa7b7b235791572cf3e715",
    patched: "bce5311f5d12d03049c019442c4510ab14cda9eafdb90c98b602af56a15bad72",
    replacements: [
      [
        "  macOptionClickForcesSelection: false,",
        "  macOptionClickForcesSelection: false,\n  termfaroMouseSelection: false,",
      ],
    ],
  },
  "src/common/services/Services.ts": {
    base: "2e2147e7147b05ffd9ffad4fe7ba8f3762a0323c2f4e05e39033086a1fccad91",
    patched: "acea661266f76e584480b4aa09a9b7ff12dd917035f53c33d90c7c1232e3c6ac",
    replacements: [
      [
        "  macOptionClickForcesSelection?: boolean;",
        "  macOptionClickForcesSelection?: boolean;\n  termfaroMouseSelection?: boolean;",
      ],
    ],
  },
  "typings/xterm.d.ts": {
    base: "d0a940522167f1fc1e1988dc5582aa202a311e2337682d8c5486c0f5ec56bdc9",
    patched: "30ea7c2614b80932efb6b6e08e3c3d8c966e20c128f67253601c06b57e01bd02",
    replacements: [
      [
        "    macOptionClickForcesSelection?: boolean;",
        "    macOptionClickForcesSelection?: boolean;\n\n    /** Prefer local primary-button selection; Alt/Option sends application mouse events. */\n    termfaroMouseSelection?: boolean;",
      ],
    ],
  },
};

const sha256 = (text) => createHash("sha256").update(text).digest("hex");

export function patchXtermFile(relativePath, content, packageVersion) {
  if (packageVersion !== version)
    throw new Error(
      `Termfaro requires @xterm/xterm ${version}, found ${packageVersion}.`,
    );
  const target = Object.hasOwn(targets, relativePath)
    ? targets[relativePath]
    : null;
  const transfer = Object.hasOwn(transferPatches, relativePath)
    ? transferPatches[relativePath]
    : null;
  const selection = Object.hasOwn(selectionPatches, relativePath)
    ? selectionPatches[relativePath]
    : null;
  const actual = sha256(content);
  if (selection !== null && actual === selection.patched) return content;
  const patchSelection = (text) => {
    if (selection === null) return text;
    const hash = sha256(text);
    if (hash !== selection.base && hash !== selection.previous)
      throw new Error(`Unrecognized xterm selection base SHA-256: ${relativePath}`);
    const replace = (edits) => {
      for (const [before, after] of edits) {
        if (text.indexOf(before) === -1 || text.indexOf(before) !== text.lastIndexOf(before))
          throw new Error(`The pinned xterm selection patch does not match ${relativePath}.`);
        text = text.replace(before, after);
      }
    };
    if (hash === selection.base) {
      replace(selection.replacements);
      if (selection.previous !== undefined && sha256(text) !== selection.previous)
        throw new Error(`Unexpected previous xterm selection SHA-256: ${relativePath}`);
    }
    replace(selection.followUps ?? []);
    if (sha256(text) !== selection.patched)
      throw new Error(`Unexpected xterm selection SHA-256: ${relativePath}`);
    return text;
  };
  if (selection !== null && actual === selection.previous) return patchSelection(content);
  if (transfer !== null && actual === transfer.patched) return patchSelection(content);
  const patchTransfer = (text) => {
    if (transfer === null) return text;
    const hash = sha256(text);
    if (hash !== transfer.base && hash !== transfer.previous && hash !== transfer.legacy)
      throw new Error(`Unrecognized xterm transfer base SHA-256: ${relativePath}`);
    const replacements = hash === transfer.base ? transfer.replacements : [];
    const followUps = hash === transfer.legacy ? [] : (transfer.followUps ?? []);
    for (const [before, after] of [...replacements, ...followUps]) {
      if (
        text.indexOf(before) === -1 ||
        text.indexOf(before) !== text.lastIndexOf(before)
      )
        throw new Error(
          `The pinned xterm transfer patch does not match ${relativePath}.`,
        );
      text = text.replace(before, after);
    }
    if (hash === transfer.previous || hash === transfer.legacy)
      text = text
        .replaceAll("termatoTransferState", "termfaroTransferState")
        .replaceAll("termatoRestoreCheckpoint", "termfaroRestoreCheckpoint")
        .replaceAll("ITermato", "ITermfaro");
    if (sha256(text) !== transfer.patched)
      throw new Error(`Unexpected xterm transfer SHA-256: ${relativePath}`);
    return text;
  };
  if (transfer !== null && (actual === transfer.previous || actual === transfer.legacy))
    return patchSelection(patchTransfer(content));
  if (target === null) {
    if (transfer !== null) return patchSelection(patchTransfer(content));
    if (selection !== null) return patchSelection(content);
    throw new Error(`Unknown xterm patch target: ${relativePath}`);
  }
  if (actual === target.patched) return patchSelection(patchTransfer(content));
  if (actual !== target.original && actual !== target.previous)
    throw new Error(
      `Unrecognized @xterm/xterm ${relativePath} SHA-256: ${actual}`,
    );
  let patched = content;
  const replace = (edits) => {
    for (const [before, after] of edits) {
      if (
        patched.indexOf(before) === -1 ||
        patched.indexOf(before) !== patched.lastIndexOf(before)
      )
        throw new Error(
          `The pinned xterm patch does not match ${relativePath}.`,
        );
      patched = patched.replace(before, after);
    }
  };
  if (actual === target.original) {
    replace(target.replacements);
    if (sha256(patched) !== target.previous)
      throw new Error(
        `Unexpected first-stage ${relativePath} SHA-256: ${sha256(patched)}`,
      );
  }
  replace(target.followUps);
  if (sha256(patched) !== target.patched)
    throw new Error(
      `Unexpected patched ${relativePath} SHA-256: ${sha256(patched)}`,
    );
  return patchSelection(patchTransfer(patched));
}

function main() {
  const project = dirname(dirname(fileURLToPath(import.meta.url)));
  const packageDirectory = join(project, "node_modules/@xterm/xterm");
  const packageVersion = JSON.parse(
    readFileSync(join(packageDirectory, "package.json"), "utf8"),
  ).version;
  // Validate every file before replacing any part of the installed package.
  const updates = [
    ...new Set([...Object.keys(targets), ...Object.keys(transferPatches), ...Object.keys(selectionPatches)]),
  ].map((relativePath) => {
    const path = join(packageDirectory, relativePath);
    const original = readFileSync(path, "utf8");
    return {
      path,
      original,
      patched: patchXtermFile(relativePath, original, packageVersion),
    };
  });
  let changed = 0;
  for (const { path, original, patched } of updates) {
    if (original === patched) continue;
    const temporary = `${path}.termfaro-${process.pid}`;
    writeFileSync(temporary, patched, { flag: "wx" });
    try {
      renameSync(temporary, path);
    } catch (error) {
      unlinkSync(temporary);
      throw error;
    }
    changed++;
  }
  console.log(
    `Termfaro xterm ${version} input, transfer and selection patches verified (${changed} files updated).`,
  );
}

if (
  process.argv[1] !== undefined &&
  import.meta.url === pathToFileURL(process.argv[1]).href
) {
  try {
    main();
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
